mod clients;
mod failure;
mod task_marks;

use crate::{
    prompts,
    store::{Login, SavedTool, Store},
};
use rmcp::{
    ErrorData, RoleClient,
    model::{ClientConfig, Implementation, ProtocolVersion, Tool},
    service::{ClientLifecycleMode, ClientServiceExt, RunningService},
    transport::{
        StreamableHttpClientTransport,
        streamable_http_client::{StreamableHttpClient, StreamableHttpClientTransportConfig},
    },
};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use std::time::Duration;
use task_marks::HidesTaskOnlyTools;
use tokio::time::timeout;

pub use clients::{always_means_this_machine, client};
pub use failure::{Failure, explain_failure, failed, never_connected, unanswered};

pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

const PATIENCE: Duration = Duration::from_secs(10);

pub type Connection = RunningService<RoleClient, ClientConfig>;

pub async fn list(client: &reqwest::Client, login: &Login) -> Result<Vec<Tool>, ErrorData> {
    tools(client, &login.url, login.key.as_ref())
        .await
        .map_err(|failure| explain_failure(login, &failure))
}

pub async fn tools(
    client: &reqwest::Client,
    url: &str,
    key: Option<&SecretString>,
) -> Result<Vec<Tool>, Failure> {
    let list = async {
        let client = HidesTaskOnlyTools::new(client);
        let connection = open(&client, url, key).await?;
        client.learn_if_the_server_has_tasks(&connection);
        Ok(connection.list_all_tools().await?)
    };
    let mut tools = timeout(PATIENCE, list)
        .await
        .unwrap_or(Err(Failure::Unreachable))?;
    tools.retain(|tool| Store::can_hold(&tool.name));
    Ok(tools)
}

pub fn to_save(tool: &Tool) -> SavedTool {
    let schema = Value::Object((*tool.input_schema).clone());
    SavedTool {
        name: tool.name.to_string(),
        wants_headers: may_want_headers(&schema),
    }
}

fn may_want_headers(schema: &Value) -> bool {
    match schema {
        Value::Object(parts) => {
            parts.contains_key("x-mcp-header") || parts.values().any(may_want_headers)
        }
        Value::Array(parts) => parts.iter().any(may_want_headers),
        _ => false,
    }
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
    client: &reqwest::Client,
    login: &Login,
) -> Result<Connection, ErrorData> {
    open(client, &login.url, login.key.as_ref())
        .await
        .map_err(|failure| explain_failure(login, &failure))
}

async fn open(
    client: &impl StreamableHttpClient<Error = reqwest::Error>,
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
