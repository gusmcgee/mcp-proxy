use crate::store::Credential;
use rmcp::{
    RoleClient,
    model::{GetExtensions, JsonRpcMessage, ServerResult},
    service::{InboundStreamOrigin, RxJsonRpcMessage, TxJsonRpcMessage},
    transport::Transport,
};
use secrecy::ExposeSecret;
use serde::Serialize;
use serde_json::{Serializer, Value, ser::Formatter};
use std::{
    io::{self, Write, sink},
    mem::take,
};
use tokio::sync::watch;
use url::{Url, form_urlencoded};

const HIDDEN: &str = "[hidden]";
const SHORTEST_KEY: usize = 8;
const SHORTEST_IN_ADDRESS: usize = 16;

pub struct HidesSecrets<T> {
    transport: T,
    url: Url,
    credential: watch::Receiver<Credential>,
    key: Vec<String>,
    key_and_address: Vec<String>,
}

impl<T> HidesSecrets<T> {
    pub fn new(transport: T, url: &Url, credential: watch::Receiver<Credential>) -> Self {
        let mut hides = Self {
            transport,
            url: url.clone(),
            credential,
            key: Vec::new(),
            key_and_address: Vec::new(),
        };
        hides.learn();
        hides
    }

    fn learn(&mut self) {
        let (url, credential) = (&self.url, self.credential.borrow_and_update());
        let saved = match &*credential {
            Credential::Open => vec![],
            Credential::Key { key, .. } => vec![key],
            Credential::SignIn(sign_in) => {
                let tokens = &sign_in.tokens;
                let more = tokens.refresh.iter().chain(&sign_in.client.secret);
                [&tokens.access].into_iter().chain(more).collect()
            }
        };
        let saved = saved.into_iter().map(ExposeSecret::expose_secret);
        let parts = saved.flat_map(|key| [key].into_iter().chain(without_prefix(key)));
        let key = in_every_form(parts, SHORTEST_KEY);

        let in_path = url.path_segments().into_iter().flatten();
        let as_written = url.query().unwrap_or_default().split('&');
        let as_written = as_written.map(|part| part.split_once('=').unwrap_or((part, "")));
        let as_written = as_written.map(|(name, value)| value_or_lone_name(name, value).to_owned());
        let decoded = url.query_pairs();
        let decoded = decoded.map(|(name, value)| value_or_lone_name(&name, &value).to_owned());
        let in_query: Vec<_> = as_written.chain(decoded).collect();
        let parts = in_path.chain(in_query.iter().map(String::as_str));
        let address = in_every_form(parts, SHORTEST_IN_ADDRESS);
        self.key_and_address = key.iter().cloned().chain(address).collect();
        self.key = key;
    }
}

fn value_or_lone_name<'a>(name: &'a str, value: &'a str) -> &'a str {
    let is_only_base64_padding = value.chars().all(|character| character == '=');
    if is_only_base64_padding { name } else { value }
}

fn without_prefix(key: &str) -> Option<&str> {
    let (_, rest) = key.trim().split_once(char::is_whitespace)?;
    Some(rest.trim_start())
}

fn in_every_form<'a>(parts: impl Iterator<Item = &'a str>, shortest: usize) -> Vec<String> {
    let mut forms = Vec::new();
    for part in parts.filter(|part| part.chars().count() >= shortest) {
        let url_encoded = form_urlencoded::byte_serialize(part.as_bytes()).collect();
        for form in [part.to_owned(), url_encoded] {
            if !forms.contains(&form) {
                forms.push(form);
            }
        }
    }
    forms
}

impl<T: Transport<RoleClient>> Transport<RoleClient> for HidesSecrets<T> {
    type Error = T::Error;

    fn send(
        &mut self,
        message: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        self.transport.send(message)
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        let message = self.transport.receive().await?;
        if self.credential.has_changed().unwrap_or(false) {
            self.learn();
        }
        let secrets = if is_error(&message) {
            &self.key_and_address
        } else {
            &self.key
        };
        if secrets.is_empty() || !may_contain(&message, secrets) {
            return Some(message);
        }
        let came_in = match &message {
            JsonRpcMessage::Request(message) => message.request.extensions().get().cloned(),
            _ => None,
        };
        let mut message = serde_json::to_value(message).ok()?;
        hide(&mut message, secrets);
        let mut message: RxJsonRpcMessage<RoleClient> = serde_json::from_value(message).ok()?;
        if let JsonRpcMessage::Request(message) = &mut message
            && let Some(came_in) = came_in
        {
            let extensions = message.request.extensions_mut();
            extensions.insert::<InboundStreamOrigin>(came_in);
        }
        Some(message)
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.transport.close().await
    }
}

fn is_error(message: &RxJsonRpcMessage<RoleClient>) -> bool {
    match message {
        JsonRpcMessage::Error(_) => true,
        JsonRpcMessage::Response(response) => {
            matches!(&response.result, ServerResult::CallToolResult(result) if result.is_error == Some(true))
        }
        _ => false,
    }
}

struct Search<'a> {
    unescaped_parts: Vec<&'a str>,
}

impl Formatter for Search<'_> {
    fn write_string_fragment<W: ?Sized + Write>(
        &mut self,
        _: &mut W,
        text: &str,
    ) -> io::Result<()> {
        if self.unescaped_parts.iter().any(|part| text.contains(part)) {
            return Err(io::Error::other("found"));
        }
        Ok(())
    }
}

fn may_contain(message: &impl Serialize, secrets: &[String]) -> bool {
    let parts = secrets.iter().map(|secret| longest_unescaped_part(secret));
    let search = Search {
        unescaped_parts: parts.collect(),
    };
    let mut serializer = Serializer::with_formatter(sink(), search);
    message.serialize(&mut serializer).is_err()
}

fn longest_unescaped_part(secret: &str) -> &str {
    let parts = secret.split(['"', '\\', '\t']);
    parts.max_by_key(|part| part.len()).unwrap_or_default()
}

fn hide(value: &mut Value, secrets: &[String]) {
    match value {
        Value::String(text) => hide_in_text(text, secrets),
        Value::Array(values) => values.iter_mut().for_each(|value| hide(value, secrets)),
        Value::Object(fields) => {
            for (mut name, mut value) in take(fields) {
                hide_in_text(&mut name, secrets);
                hide(&mut value, secrets);
                fields.insert(name, value);
            }
        }
        _ => {}
    }
}

fn hide_in_text(text: &mut String, secrets: &[String]) {
    for secret in secrets {
        if text.contains(secret) {
            *text = text.replace(secret, HIDDEN);
        }
    }
}
