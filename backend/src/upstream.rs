//! Connections to the servers of logins, and what an app hears when one doesn't work.

use crate::{
    prompts,
    store::{Login, Store},
};
use anyhow::Context;
use axum::http::StatusCode;
use reqwest::redirect::{Action, Attempt, Policy};
use rmcp::{
    ErrorData, RoleClient,
    model::{ClientConfig, Implementation, ProtocolVersion, Tool},
    service::{ClientInitializeError, ClientLifecycleMode, ClientServiceExt, RunningService},
    transport::{
        DynamicTransportError, StreamableHttpClientTransport,
        streamable_http_client::{StreamableHttpClientTransportConfig, StreamableHttpError},
    },
};
use rustls::{client::Resumption, crypto::aws_lc_rs::default_provider};
use rustls_platform_verifier::BuilderVerifierExt;
use secrecy::ExposeSecret;
use std::{sync::Arc, time::Duration};
use tokio::time::timeout;

/// The largest message in either direction. An attachment easily passes the library's own 4 MB.
pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

/// How long a server may take to accept a connection, or to list its tools.
const PATIENCE: Duration = Duration::from_secs(10);

pub type Connection = RunningService<RoleClient, ClientConfig>;

/// What opens every connection. The system's certificates are all that logins share through it.
///
/// Reading those is slow and holds up everything else, so it happens only once.
pub fn client() -> anyhow::Result<reqwest::Client> {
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
        .build()?;
    Ok(client)
}

/// The tools that a login's server has now, under its own names.
pub async fn list(client: &reqwest::Client, login: &Login) -> Result<Vec<Tool>, ErrorData> {
    let list = async {
        let connection = connect(client, login).await?;
        connection.list_all_tools().await.map_err(|_| failed(login))
    };
    let mut tools = timeout(PATIENCE, list)
        .await
        .unwrap_or_else(|_| Err(failed(login)))?;
    // Nobody could call these.
    tools.retain(|tool| Store::can_hold(&tool.name));
    Ok(tools)
}

/// Opens a connection for one request. It closes when it's dropped.
pub async fn connect(client: &reqwest::Client, login: &Login) -> Result<Connection, ErrorData> {
    let config = StreamableHttpClientTransportConfig::with_uri(&*login.url)
        .auth_header(login.key.expose_secret())
        .max_json_response_size(MAX_MESSAGE)
        .max_sse_event_size(MAX_MESSAGE)
        // It would send a call again.
        .reinit_on_expired_session(false);
    let transport = StreamableHttpClientTransport::with_client(client.clone(), config);
    let mode = ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        legacy_version: Some(ProtocolVersion::V_2025_11_25),
    };
    let own = ClientConfig::new(prompts::capabilities(), own_name());
    match timeout(PATIENCE, own.serve_with_lifecycle(transport, mode)).await {
        Ok(Ok(connection)) => Ok(connection),
        Ok(Err(ClientInitializeError::TransportError { error, .. })) if never_connected(&error) => {
            Err(unreachable(login))
        }
        Ok(Err(_)) => Err(failed(login)),
        Err(_) => Err(unreachable(login)),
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

pub fn unreachable(login: &Login) -> ErrorData {
    explain(format!(
        "The server of the login {:?} can't be reached.",
        login.label
    ))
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
