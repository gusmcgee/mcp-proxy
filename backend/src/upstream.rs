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
use std::time::Duration;
use tokio::time::timeout;
use url::Url;

pub use clients::{Clients, LeadsHere, NotAllowed, is_localhost};
pub use failure::{
    Failure, explain_failure, failed, never_connected, nothing_on_localhost, unanswered,
};

pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

const PATIENCE: Duration = Duration::from_secs(10);

pub type Connection = RunningService<RoleClient, ClientConfig>;

pub async fn list(clients: &Clients, login: &Login) -> Result<Vec<Tool>, ErrorData> {
    tools(clients, &login.url, login.key.as_ref())
        .await
        .map_err(|failure| explain_failure(login, &failure))
}

pub async fn tools(
    clients: &Clients,
    url: &str,
    key: Option<&SecretString>,
) -> Result<Vec<Tool>, Failure> {
    let list = async {
        let connection = open(clients, url, key).await?;
        Ok(connection.list_all_tools().await?)
    };
    let mut tools = timeout(PATIENCE, list)
        .await
        .unwrap_or(Err(Failure::Unreachable))?;
    tools.retain(|tool| Store::can_hold(&tool.name));
    Ok(tools)
}

// rmcp repeats parameters as headers only for tools that it has listed on the same connection.
pub async fn learn_headers(connection: &Connection, login: &Login) -> Result<(), ErrorData> {
    let failure = match timeout(PATIENCE, connection.list_all_tools()).await {
        Ok(Ok(_)) => return Ok(()),
        Ok(Err(error)) => error.into(),
        Err(_) => Failure::Unreachable,
    };
    Err(explain_failure(login, &failure))
}

pub async fn connect_for_one_call(
    clients: &Clients,
    login: &Login,
) -> Result<Connection, ErrorData> {
    open(clients, &login.url, login.key.as_ref())
        .await
        .map_err(|failure| explain_failure(login, &failure))
}

async fn open(
    clients: &Clients,
    url: &str,
    key: Option<&SecretString>,
) -> Result<Connection, Failure> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url)
        .max_json_response_size(MAX_MESSAGE)
        .max_sse_event_size(MAX_MESSAGE)
        // rmcp would send a call again when the server has ended the session.
        .reinit_on_expired_session(false);
    if let Some(key) = key {
        config = config.auth_header(key.expose_secret());
    }
    let address = Url::parse(url).map_err(|_| Failure::Unusable)?;
    let client = clients
        .for_server(&address)
        .map_err(|LeadsHere| Failure::LeadsToThisMachine)?;
    let transport = StreamableHttpClientTransport::with_client(client.clone(), config);
    let mode = ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        legacy_version: Some(ProtocolVersion::V_2025_11_25),
    };
    let own = ClientConfig::new(prompts::capabilities_without_an_app(), own_name());
    match timeout(PATIENCE, own.serve_with_lifecycle(transport, mode)).await {
        Ok(opened) => Ok(opened?),
        Err(_) => Err(Failure::Unreachable),
    }
}

pub fn own_name() -> Implementation {
    Implementation::new("mcp-proxy", env!("CARGO_PKG_VERSION"))
}
