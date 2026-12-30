//! Connections to the servers of logins.

mod clients;
mod failure;

use crate::{
    prompts,
    store::{Login, Store},
};
use rmcp::{
    ErrorData, RoleClient,
    model::{ClientConfig, Implementation, ProtocolVersion, Tool},
    service::{ClientLifecycleMode, ClientServiceExt, RunningService},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use std::time::Duration;
use tokio::time::timeout;

pub use clients::{client, is_here};
pub use failure::{Failure, explain_failure, failed, never_connected, unanswered};

/// The largest message in either direction. An attachment easily passes the library's own 4 MB.
pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

/// How long a server may take to accept a connection, or to list its tools.
const PATIENCE: Duration = Duration::from_secs(10);

pub type Connection = RunningService<RoleClient, ClientConfig>;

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

pub fn own_name() -> Implementation {
    Implementation::new("mcp-proxy", env!("CARGO_PKG_VERSION"))
}
