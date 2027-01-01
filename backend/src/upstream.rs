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
use tokio::time::{Instant, timeout, timeout_at};
use url::Url;

pub use clients::{Clients, LeadsHere, NotAllowed, is_localhost};
pub use failure::{Failure, explain_failure, failed, never_connected, nothing_answers, unanswered};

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
    let deadline = Instant::now() + PATIENCE;
    let list = async {
        let connection = open(clients, url, key).await?;
        Ok(connection.list_all_tools().await?)
    };
    let mut tools = match timeout_at(deadline, list).await {
        Ok(Ok(tools)) => tools,
        Ok(Err(failure)) => return Err(look_closer(clients, url, failure, deadline).await),
        Err(_) => return Err(Failure::Unreachable),
    };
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
    let deadline = Instant::now() + PATIENCE;
    match open(clients, &login.url, login.key.as_ref()).await {
        Ok(connection) => Ok(connection),
        Err(failure) => {
            let failure = look_closer(clients, &login.url, failure, deadline).await;
            Err(explain_failure(login, &failure))
        }
    }
}

// rmcp passes on no header of a 502, and a server can answer 502 itself.
async fn look_closer(clients: &Clients, url: &str, failure: Failure, deadline: Instant) -> Failure {
    let (Failure::BadGateway, Ok(url)) = (&failure, Url::parse(url)) else {
        return failure;
    };
    match timeout_at(deadline, clients.silent_port_on_localhost(&url)).await {
        Ok(Some(port)) => Failure::NothingOnLocalhost { port },
        _ => failure,
    }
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
