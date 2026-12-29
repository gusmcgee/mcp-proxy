//! Connections to the servers of logins, and what an app hears when one doesn't work.

use crate::{
    prompts,
    store::{Login, Store},
};
use anyhow::Context;
use axum::http::StatusCode;
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::{Action, Attempt, Policy},
};
use rmcp::{
    ErrorData, RoleClient,
    model::{ClientConfig, Implementation, ProtocolVersion, Tool},
    service::{
        ClientInitializeError, ClientLifecycleMode, ClientServiceExt, RunningService, ServiceError,
    },
    transport::{
        DynamicTransportError, StreamableHttpClientTransport,
        streamable_http_client::{StreamableHttpClientTransportConfig, StreamableHttpError},
    },
};
use rustls::{client::Resumption, crypto::aws_lc_rs::default_provider};
use rustls_platform_verifier::BuilderVerifierExt;
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use std::{
    error::Error,
    fmt,
    future::ready,
    io,
    iter::successors,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{net::lookup_host, time::timeout};

/// The largest message in either direction. An attachment easily passes the library's own 4 MB.
pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

/// How long a server may take to accept a connection, or to list its tools.
const PATIENCE: Duration = Duration::from_secs(10);

pub type Connection = RunningService<RoleClient, ClientConfig>;

/// What opens every connection. The system's certificates are all that logins share through it.
///
/// Reading those is slow and holds up everything else, so it happens only once.
pub fn client() -> anyhow::Result<reqwest::Client> {
    client_with(Names(look_up))
}

fn client_with(names: impl Resolve + 'static) -> anyhow::Result<reqwest::Client> {
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()
        .context("the system's certificates can't be used")?
        .with_no_client_auth();
    tls.alpn_protocols = vec!["http/1.1".into()];
    // Otherwise a new connection could continue the encrypted session of another login.
    tls.resumption = Resumption::disabled();
    let client = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        // No connection is kept after its request, so none is ever used for another login.
        .pool_max_idle_per_host(0)
        .redirect(Policy::custom(follow))
        .dns_resolver(names)
        .build()?;
    Ok(client)
}

/// Looks names up with the function in it, and refuses those that lead to this machine.
///
/// A name can lead somewhere else later, so this happens for every connection. Only the addresses that were checked are
/// connected to. An address made of numbers never gets here: `check::usable` refuses it before it's saved, and only
/// `seed`, which isn't part of the app, saves one without asking.
struct Names<L>(L);

impl<L, F> Resolve for Names<L>
where
    L: Fn(String) -> F + Send + Sync,
    F: Future<Output = io::Result<Vec<SocketAddr>>> + Send + 'static,
{
    fn resolve(&self, name: Name) -> Resolving {
        let plain = name.as_str().trim_end_matches('.').to_ascii_lowercase();
        // These always mean this machine, but not every system knows the second kind.
        if plain == "localhost" || plain.ends_with(".localhost") {
            return Box::pin(ready(Err(LeadsHere.into())));
        }
        // With a dot at its end, a name can lead somewhere else than without.
        let found = (self.0)(name.as_str().to_owned());
        Box::pin(async move {
            let found = found.await?;
            if found.iter().any(|address| is_here(address.ip())) {
                return Err(LeadsHere.into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

async fn look_up(name: String) -> io::Result<Vec<SocketAddr>> {
    Ok(lookup_host((name, 0)).await?.collect())
}

/// Whether this address always means the machine that uses it.
pub fn is_here(address: IpAddr) -> bool {
    let address = address.to_canonical();
    address.is_loopback() || address.is_unspecified()
}

/// Why a name was refused.
#[derive(Debug)]
struct LeadsHere;

impl fmt::Display for LeadsHere {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("the name leads to this machine")
    }
}

impl Error for LeadsHere {}

/// Why a server can't be used.
pub enum Failure {
    /// Its name leads to this machine.
    Here,
    /// Its certificate isn't valid, so nothing was sent to it.
    Certificate,
    /// Nothing answered, or not to the end, or only to say that it's not working now.
    Unreachable,
    SignIn,
    /// It leads to another server, which wasn't asked.
    Moved,
    /// Something else answered.
    Unusable,
}

impl From<ClientInitializeError> for Failure {
    fn from(error: ClientInitializeError) -> Self {
        match error {
            ClientInitializeError::TransportError { error, .. } => error.into(),
            ClientInitializeError::LegacyFallbackFailed { fallback, .. } => (*fallback).into(),
            ClientInitializeError::ConnectionClosed(_) => Self::Unreachable,
            _ => Self::Unusable,
        }
    }
}

impl From<ServiceError> for Failure {
    fn from(error: ServiceError) -> Self {
        match error {
            ServiceError::TransportSend(error) => error.into(),
            ServiceError::TransportClosed => Self::Unreachable,
            _ => Self::Unusable,
        }
    }
}

impl From<DynamicTransportError> for Failure {
    fn from(error: DynamicTransportError) -> Self {
        let Some(error) = error
            .error
            .downcast_ref::<StreamableHttpError<reqwest::Error>>()
        else {
            return Self::Unusable;
        };
        match error {
            StreamableHttpError::Client(error) if leads_here(error) => Self::Here,
            StreamableHttpError::Client(error) if distrusts(error) => Self::Certificate,
            // The second is only for 429 and from 500 on.
            StreamableHttpError::Client(_) | StreamableHttpError::HttpStatus(_) => {
                Self::Unreachable
            }
            StreamableHttpError::AuthRequired(_) | StreamableHttpError::InsufficientScope(_) => {
                Self::SignIn
            }
            // The library passes on the other statuses only as text: "HTTP 404 Not Found: " and the answer.
            StreamableHttpError::UnexpectedServerResponse(text) => {
                match text.strip_prefix("HTTP ").and_then(|text| text.get(..3)) {
                    Some("401" | "403") => Self::SignIn,
                    Some(status) if status.starts_with('3') => Self::Moved,
                    _ => Self::Unusable,
                }
            }
            _ => Self::Unusable,
        }
    }
}

fn leads_here(error: &reqwest::Error) -> bool {
    causes(error).any(|error| error.is::<LeadsHere>())
}

fn distrusts(error: &reqwest::Error) -> bool {
    causes(error).any(|error| {
        let error = error.downcast_ref();
        matches!(error, Some(rustls::Error::InvalidCertificate(_)))
    })
}

/// The error and everything that led to it.
fn causes(error: &reqwest::Error) -> impl Iterator<Item = &(dyn Error + 'static)> {
    let first: &(dyn Error + 'static) = error;
    successors(Some(first), |&error| {
        match error.downcast_ref::<io::Error>() {
            // Its source skips the error that it was made from.
            Some(error) => error.get_ref().map(|error| error as _),
            None => error.source(),
        }
    })
}

/// The tools that a login's server has now, under its own names.
pub async fn list(client: &reqwest::Client, login: &Login) -> Result<Vec<Tool>, ErrorData> {
    tools(client, &login.url, login.key.as_ref())
        .await
        .map_err(|failure| explain_failure(login, &failure))
}

/// The tools that a server has now.
pub async fn tools(
    client: &reqwest::Client,
    url: &str,
    key: Option<&SecretString>,
) -> Result<Vec<Tool>, Failure> {
    let list = async {
        let connection = open(client, url, key).await?;
        Ok(connection.list_all_tools().await?)
    };
    let mut tools = timeout(PATIENCE, list)
        .await
        .unwrap_or(Err(Failure::Unreachable))?;
    // Nobody could call these.
    tools.retain(|tool| Store::can_hold(&tool.name));
    Ok(tools)
}

/// What a call needs to know about a tool later: its name, and whether it wants some parameters repeated as headers.
pub fn to_save(tool: &Tool) -> (String, bool) {
    let schema = Value::Object((*tool.input_schema).clone());
    (tool.name.to_string(), wants_headers(&schema))
}

/// This also finds what only looks like the mark, such as a parameter with that name. Then a call lists for nothing.
fn wants_headers(schema: &Value) -> bool {
    match schema {
        Value::Object(parts) => {
            parts.contains_key("x-mcp-header") || parts.values().any(wants_headers)
        }
        Value::Array(parts) => parts.iter().any(wants_headers),
        _ => false,
    }
}

/// Has the library repeat parameters as headers from now on. It does that for the tools it has listed on the connection.
pub async fn learn_headers(connection: &Connection, login: &Login) -> Result<(), ErrorData> {
    let failure = match timeout(PATIENCE, connection.list_all_tools()).await {
        Ok(Ok(_)) => return Ok(()),
        Ok(Err(error)) => error.into(),
        Err(_) => Failure::Unreachable,
    };
    Err(explain_failure(login, &failure))
}

/// Opens a connection for one request. It closes when it's dropped.
pub async fn connect(client: &reqwest::Client, login: &Login) -> Result<Connection, ErrorData> {
    open(client, &login.url, login.key.as_ref())
        .await
        .map_err(|failure| explain_failure(login, &failure))
}

async fn open(
    client: &reqwest::Client,
    url: &str,
    key: Option<&SecretString>,
) -> Result<Connection, Failure> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url)
        .max_json_response_size(MAX_MESSAGE)
        .max_sse_event_size(MAX_MESSAGE)
        // It would send a call again.
        .reinit_on_expired_session(false);
    if let Some(key) = key {
        config = config.auth_header(key.expose_secret());
    }
    let transport = StreamableHttpClientTransport::with_client(client.clone(), config);
    let mode = ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        legacy_version: Some(ProtocolVersion::V_2025_11_25),
    };
    let own = ClientConfig::new(prompts::capabilities(), own_name());
    match timeout(PATIENCE, own.serve_with_lifecycle(transport, mode)).await {
        Ok(opened) => Ok(opened?),
        Err(_) => Err(Failure::Unreachable),
    }
}

/// Follows a server that moved its address, but not to another server, which would get the message.
/// The other kinds of redirect lose the message.
fn follow(attempt: Attempt) -> Action {
    let keeps_message = [
        StatusCode::TEMPORARY_REDIRECT,
        StatusCode::PERMANENT_REDIRECT,
    ]
    .contains(&attempt.status());
    let so_far = attempt.previous();
    let same_server = so_far[0].origin() == attempt.url().origin();
    if keeps_message && same_server && so_far.len() <= 10 {
        attempt.follow()
    } else {
        attempt.stop()
    }
}

/// Whether the server can't have received anything.
pub fn never_connected(error: &DynamicTransportError) -> bool {
    matches!(
        error.error.downcast_ref(),
        Some(StreamableHttpError::<reqwest::Error>::Client(error)) if error.is_connect()
    )
}

pub fn own_name() -> Implementation {
    Implementation::new("mcp-proxy", env!("CARGO_PKG_VERSION"))
}

// What an app hears when a call doesn't work out. The library's own errors can hold the server's whole URL or parts of
// its answer, and either can hold a key, so they aren't passed on or logged.

pub fn explain_failure(login: &Login, failure: &Failure) -> ErrorData {
    match failure {
        Failure::Certificate => explain(format!(
            "The certificate of the login {:?}'s server isn't valid, so nothing was sent to it.",
            login.label
        )),
        Failure::Here | Failure::Unreachable => explain(format!(
            "The server of the login {:?} can't be reached.",
            login.label
        )),
        Failure::SignIn | Failure::Moved | Failure::Unusable => failed(login),
    }
}

pub fn failed(login: &Login) -> ErrorData {
    explain(format!("The login {:?} didn't work.", login.label))
}

pub fn unanswered(login: &Login) -> ErrorData {
    explain(format!(
        "The login {:?} didn't answer, so it isn't known whether the call went through.",
        login.label
    ))
}

fn explain(message: String) -> ErrorData {
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        net::{Ipv4Addr, UdpSocket},
        sync::atomic::{AtomicUsize, Ordering::SeqCst},
    };

    /// Every request looks the name up again, so what it leads to is checked each time.
    #[tokio::test]
    async fn a_name_cant_lead_to_localhost_later() {
        // This only asks the system which of its addresses it would use. It sends nothing.
        let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
        socket.connect("192.0.2.1:9").unwrap();
        let outside = socket.local_addr().unwrap().ip();

        let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
        let url = format!(
            "http://machine.example.:{}",
            listener.local_addr().unwrap().port()
        );
        let connections = Arc::new(AtomicUsize::new(0));
        let seen = connections.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                seen.fetch_add(1, SeqCst);
                let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
                tokio::io::AsyncWriteExt::write_all(&mut stream, answer)
                    .await
                    .unwrap();
            }
        });

        let looked_up = AtomicUsize::new(0);
        let client = client_with(Names(move |name| {
            assert_eq!(name, "machine.example.");
            let own = IpAddr::from(Ipv4Addr::LOCALHOST);
            let found = match looked_up.fetch_add(1, SeqCst) {
                0 => vec![outside],
                1 => vec![own],
                // One that's fine doesn't make up for one that isn't.
                _ => vec![outside, own],
            };
            async move { Ok(found.into_iter().map(|ip| (ip, 0).into()).collect()) }
        }))
        .unwrap();

        assert!(client.get(&url).send().await.is_ok());
        for _ in 0..2 {
            let error = client.get(&url).send().await.unwrap_err();
            assert!(leads_here(&error), "{error:?}");
        }
        assert_eq!(connections.load(SeqCst), 1);
    }
}
