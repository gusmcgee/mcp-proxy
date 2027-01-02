use super::{
    Account, AuthServer, Client, LONGEST_WAIT_AFTER_USING_UP_A_TOKEN, Said, SecretIn, Wrong,
    account::who_signed_in, allowed, ask_and_wait, discover, text,
};
use crate::{access::unguessable, clock, upstream::Clients};
use axum::http::{
    StatusCode,
    header::{AUTHORIZATION, CONTENT_TYPE},
};
use base64::{
    Engine,
    prelude::{BASE64_STANDARD, BASE64_URL_SAFE_NO_PAD as BASE64},
};
use reqwest::RequestBuilder;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::{Duration, OffsetDateTime};
use url::{Url, form_urlencoded};

const NOT_FOR_EXTRAS: [&str; 12] = [
    "client_id",
    "code_challenge",
    "code_challenge_method",
    "nonce",
    "redirect_uri",
    "request",
    "request_uri",
    "resource",
    "response_mode",
    "response_type",
    "scope",
    "state",
];
const ONLY_FOR_NOW: [&str; 6] = [
    "fatal_error",
    "internal_error",
    "ratelimited",
    "server_error",
    "service_unavailable",
    "temporarily_unavailable",
];
const NOT_FINISHED: Wrong =
    Wrong::Unusable("The sign-in page came back with an error, so nothing was saved. Try again.");
const NO_ACCESS: Wrong = Wrong::Unusable("This server's sign-in gave no access that can be used.");

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Asked {
    pub scopes: Vec<String>,
    pub more: Vec<String>,
    #[serde(default)]
    pub untried: Vec<String>,
    pub extra: Vec<(String, String)>,
}

impl Asked {
    fn permissions_at<'a>(&'a self, server: &'a AuthServer) -> Vec<&'a str> {
        let Self {
            scopes,
            more,
            untried,
            ..
        } = self;
        let first = if scopes.is_empty() {
            &server.scopes
        } else {
            scopes
        };
        let mut all = Vec::new();
        add_new(&mut all, [first, more, untried].into_iter().flatten());
        all
    }

    pub(super) fn scopes_at<'a>(&'a self, server: &'a AuthServer) -> Vec<&'a str> {
        let mut all = self.permissions_at(server);
        if !all.is_empty() {
            add_new(&mut all, server.also.iter());
        }
        all
    }
}

fn add_new<'a>(all: &mut Vec<&'a str>, scopes: impl Iterator<Item = &'a String>) {
    for scope in scopes {
        if !all.contains(&scope.as_str()) {
            all.push(scope);
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Tokens {
    #[serde(serialize_with = "exposed")]
    pub access: SecretString,
    #[serde(serialize_with = "exposed_if_any")]
    pub refresh: Option<SecretString>,
    #[serde(with = "time::serde::timestamp::option")]
    pub ends_at: Option<OffsetDateTime>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SignIn {
    pub server: AuthServer,
    pub client: Client,
    pub asked: Asked,
    pub tokens: Tokens,
    pub account: Option<Account>,
}

impl SignIn {
    pub fn permissions(&self) -> Vec<String> {
        let all = self.asked.permissions_at(&self.server);
        all.into_iter().map(Into::into).collect()
    }
}

pub struct Answer {
    pub code: Option<String>,
    pub error: Option<String>,
    pub issuer: Option<String>,
}

pub struct Once {
    pub(super) server: AuthServer,
    pub(super) client: Client,
    pub asked: Asked,
    back: Url,
    state: String,
    verifier: String,
    pub(super) nonce: String,
}

impl Once {
    pub fn new(server: AuthServer, client: Client, asked: Asked, back: Url) -> Result<Self, Wrong> {
        if client.issuer != server.issuer {
            return Err(Wrong::Unusable(
                "This client ID belongs to another sign-in server, so it isn't sent to this one.",
            ));
        }
        let mut extras = asked.extra.iter().map(|(name, _)| name.trim());
        if extras.any(|name| NOT_FOR_EXTRAS.contains(&name)) {
            return Err(Wrong::Unusable(
                "One of the extra sign-in parameters has a name that the proxy sets itself.",
            ));
        }
        let secret = || {
            let secret = unguessable().map(|secret| BASE64.encode(secret));
            secret.map_err(|_| Wrong::Unusable("This computer gives no random numbers."))
        };
        Ok(Self {
            server,
            client,
            asked,
            back,
            state: secret()?,
            verifier: secret()?,
            nonce: secret()?,
        })
    }

    pub fn state(&self) -> &str {
        &self.state
    }

    pub fn page(&self) -> Url {
        let extra = &self.asked.extra;
        let is_extra = |wanted: &str| extra.iter().any(|(name, _)| name == wanted);
        let mut page = self.server.authorize.clone();
        let (scope, prompt) = (self.scopes().join(" "), self.server.prompts.join(" "));
        let is_ours =
            |name: &str| NOT_FOR_EXTRAS.contains(&name) || (name == "prompt" && !prompt.is_empty());
        let own = page.query_pairs().into_owned();
        let own = own.filter(|(name, _)| !is_ours(name) && !is_extra(name));
        let own: Vec<_> = own.collect();
        let challenge = BASE64.encode(Sha256::digest(&self.verifier));
        let asks = [
            ("response_type", "code"),
            ("client_id", &self.client.id),
            ("redirect_uri", self.back.as_str()),
            ("state", &self.state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("resource", &self.server.resource),
            ("scope", &scope),
            ("nonce", if self.asks_who() { &self.nonce } else { "" }),
            ("prompt", if is_extra("prompt") { "" } else { &prompt }),
        ];
        page.query_pairs_mut()
            .clear()
            .extend_pairs(own)
            .extend_pairs(asks.iter().filter(|(_, value)| !value.is_empty()))
            .extend_pairs(extra);
        page
    }

    pub fn can_be_from_there(&self, answer: &Answer) -> bool {
        match &answer.issuer {
            Some(issuer) => *issuer == self.server.issuer,
            None => !self.server.sends_issuer,
        }
    }

    pub(super) fn asks_who(&self) -> bool {
        self.scopes().contains(&"openid")
    }

    fn scopes(&self) -> Vec<&str> {
        self.asked.scopes_at(&self.server)
    }
}

pub async fn exchange(
    clients: &Clients,
    server: &Url,
    once: &Once,
    answer: &Answer,
) -> Result<SignIn, Wrong> {
    let at = &once.server;
    if !once.can_be_from_there(answer) {
        return Err(Wrong::Forged);
    }
    let code = match (&answer.error, &answer.code) {
        (Some(error), _) if error == "access_denied" => return Err(Wrong::Declined),
        (Some(error), _) if error == "invalid_scope" => return Err(Wrong::Permissions),
        (None, Some(code)) if !code.is_empty() => code,
        _ => return Err(NOT_FINISHED),
    };
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", once.back.as_str()),
        ("code_verifier", &once.verifier),
    ];
    let answer = ask_for_access(clients, server, at, &once.client, &form).await?;
    let answer = answer.ok_or(Wrong::NoAnswer)?;
    let tokens = tokens(&answer).ok_or(NO_ACCESS)?;
    let access = tokens.access.expose_secret();
    let account = who_signed_in(clients, server, once, &answer, access).await?;
    let mut asked = once.asked.clone();
    asked.more.append(&mut asked.untried);
    Ok(SignIn {
        server: at.clone(),
        client: once.client.clone(),
        asked,
        tokens,
        account,
    })
}

#[derive(Clone, Debug)]
pub struct NewAccess {
    pub tokens: Tokens,
    server: AuthServer,
}

impl NewAccess {
    pub fn replaces_the_old_in(self, sign_in: &mut SignIn) {
        sign_in.tokens = self.tokens;
        sign_in.server = self.server;
    }
}

pub async fn renew(clients: &Clients, server: &Url, now: &SignIn) -> Result<NewAccess, Wrong> {
    let old = now.tokens.refresh.as_ref().ok_or(Wrong::Ended)?;
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", old.expose_secret()),
    ];
    let mut at = where_to_renew(clients, server, &now.server).await?;
    let mut answer = ask_for_access(clients, server, &at, &now.client, &form).await?;
    if answer.is_none() {
        at = where_it_moved(clients, server, &at).await?;
        answer = ask_for_access(clients, server, &at, &now.client, &form).await?;
    }
    let new = tokens(&answer.ok_or(Wrong::NoAnswer)?).ok_or(Wrong::Ended)?;
    Ok(NewAccess {
        tokens: Tokens {
            refresh: new.refresh.or_else(|| Some(old.clone())),
            ..new
        },
        server: at,
    })
}

async fn where_to_renew(
    clients: &Clients,
    server: &Url,
    saved: &AuthServer,
) -> Result<AuthServer, Wrong> {
    let allowed = allowed(clients, server, saved.answered_at_home, &saved.token).await;
    let Err(not_allowed) = allowed else {
        return Ok(saved.clone());
    };
    let now = discover(clients, server).await?;
    now.and_then(|now| gives_access_at_the_address_of(now, saved))
        .ok_or(not_allowed)
}

async fn where_it_moved(
    clients: &Clients,
    server: &Url,
    saved: &AuthServer,
) -> Result<AuthServer, Wrong> {
    let now = discover(clients, server).await.ok().flatten();
    let now = now.filter(|now| now.issuer != saved.issuer || now.token != saved.token);
    gives_access_at_the_address_of(now.ok_or(Wrong::NoAnswer)?, saved).ok_or(Wrong::Ended)
}

fn gives_access_at_the_address_of(now: AuthServer, saved: &AuthServer) -> Option<AuthServer> {
    (now.issuer == saved.issuer).then(|| AuthServer {
        token: now.token,
        secret_in: now.secret_in,
        answered_at_home: now.answered_at_home,
        ..saved.clone()
    })
}

async fn ask_for_access(
    clients: &Clients,
    server: &Url,
    at: &AuthServer,
    client: &Client,
    fields: &[(&str, &str)],
) -> Result<Option<Value>, Wrong> {
    let request = allowed(clients, server, at.answered_at_home, &at.token)
        .await?
        .post(at.token.clone());
    let request = with_client(request, at, client, fields);
    let Said {
        status,
        page: answer,
        ..
    } = ask_and_wait(request, LONGEST_WAIT_AFTER_USING_UP_A_TOKEN).await?;
    let refuses = [
        StatusCode::BAD_REQUEST,
        StatusCode::UNAUTHORIZED,
        StatusCode::FORBIDDEN,
    ];
    let isnt_here = [
        StatusCode::NOT_FOUND,
        StatusCode::METHOD_NOT_ALLOWED,
        StatusCode::GONE,
    ];
    match text(&answer, "error") {
        Some(error) if ONLY_FOR_NOW.contains(&error) => Err(Wrong::NoAnswer),
        Some("invalid_client") if !client.registered => Err(Wrong::ClientId),
        Some("invalid_scope") => Err(Wrong::Permissions),
        Some(_) => Err(Wrong::Ended),
        None if status.is_success() && answer.is_object() => Ok(Some(answer)),
        None if refuses.contains(&status) => Err(Wrong::Ended),
        None if status.is_redirection() || isnt_here.contains(&status) => Ok(None),
        None => Err(Wrong::NoAnswer),
    }
}

fn with_client(
    mut request: RequestBuilder,
    at: &AuthServer,
    client: &Client,
    fields: &[(&str, &str)],
) -> RequestBuilder {
    let mut form = form_urlencoded::Serializer::new(String::new());
    form.extend_pairs(fields)
        .append_pair("resource", &at.resource);
    let in_header = match client.secret_in.unwrap_or(at.secret_in) {
        SecretIn::Header => true,
        SecretIn::Form => false,
        SecretIn::Either => !client.registered,
    };
    match &client.secret {
        Some(secret) if in_header => {
            let [id, secret] = [&client.id, secret.expose_secret()]
                .map(|text| form_urlencoded::byte_serialize(text.as_bytes()).collect::<String>());
            let both = BASE64_STANDARD.encode(format!("{id}:{secret}"));
            request = request.header(AUTHORIZATION, format!("Basic {both}"));
        }
        secret => {
            form.append_pair("client_id", &client.id);
            if let Some(secret) = secret {
                form.append_pair("client_secret", secret.expose_secret());
            }
        }
    }
    request
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(form.finish())
}

fn tokens(answer: &Value) -> Option<Tokens> {
    let is_bearer = text(answer, "token_type")?.eq_ignore_ascii_case("bearer");
    let fits_in_a_header = |access: &&str| access.bytes().all(|byte| byte.is_ascii_graphic());
    let access = text(answer, "access_token").filter(fits_in_a_header)?;
    let lasts = &answer["expires_in"];
    let seconds = lasts.as_f64().or_else(|| lasts.as_str()?.parse().ok());
    let seconds = seconds.filter(|seconds| (0.0..1e9).contains(seconds));
    let ends_at = seconds.map(|seconds| clock::now() + Duration::seconds_f64(seconds));
    is_bearer.then(|| Tokens {
        access: access.into(),
        refresh: text(answer, "refresh_token").map(Into::into),
        ends_at,
    })
}

pub(super) fn exposed<S: Serializer>(secret: &SecretString, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(secret.expose_secret())
}

pub(super) fn exposed_if_any<S: Serializer>(
    secret: &Option<SecretString>,
    to: S,
) -> Result<S::Ok, S::Error> {
    secret
        .as_ref()
        .map(ExposeSecret::expose_secret)
        .serialize(to)
}
