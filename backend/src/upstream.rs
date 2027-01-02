mod clients;
mod failure;
mod listener;
mod secrets;
mod too_long;

use crate::store::{Credential, Login, Store};
use listener::Listener;
use reqwest::header::HeaderValue;
use rmcp::{
    RoleClient,
    model::{
        DEFAULT_LIST_ALL_MAX_PAGES, Implementation, PaginatedRequestParams, ProtocolVersion, Tool,
    },
    service::{ClientLifecycleMode, ClientServiceExt, RunningService},
    transport::{
        StreamableHttpClientTransport, streamable_http_client::StreamableHttpClientTransportConfig,
    },
};
use secrecy::ExposeSecret;
use secrets::HidesSecrets;
use std::{
    collections::HashMap,
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::time::{Instant, timeout, timeout_at};
use too_long::{EndsUseWhenDropped, InUse, NotesTooLongAnswers};
use url::Url;

pub use clients::{Clients, NotAllowed, is_localhost};
pub use failure::{
    Failure, explain_failure, never_connected, nothing_answers, unanswered, unusable,
};
pub use listener::{Heard, Sent};

pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

const MAX_LIST: usize = 2 * 1024 * 1024;

pub const PATIENCE: Duration = Duration::from_secs(10);

pub struct Connection {
    running: RunningService<RoleClient, Listener>,
    an_answer_was_too_long: Arc<AtomicBool>,
    _in_use: EndsUseWhenDropped,
}

impl Deref for Connection {
    type Target = RunningService<RoleClient, Listener>;

    fn deref(&self) -> &Self::Target {
        &self.running
    }
}

pub async fn tools(
    clients: &Clients,
    url: &Url,
    credential: &Credential,
) -> Result<Vec<Tool>, Failure> {
    let deadline = Instant::now() + PATIENCE;
    let list = async {
        let connection = open(clients, url, credential, MAX_LIST).await?;
        whole_list(&connection).await
    };
    let mut tools = match timeout_at(deadline, list).await {
        Ok(Ok(tools)) => tools,
        Ok(Err(failure)) => return Err(look_closer(clients, url, failure, deadline).await),
        Err(_) => return Err(Failure::Silent),
    };
    tools.retain(|tool| Store::can_hold(&tool.name));
    Ok(tools)
}

async fn whole_list(connection: &Connection) -> Result<Vec<Tool>, Failure> {
    let (mut tools, mut size, mut cursor) = (Vec::new(), 0, None);
    for _ in 0..DEFAULT_LIST_ALL_MAX_PAGES {
        let asked = PaginatedRequestParams::default().with_cursor(cursor);
        let page = match connection.list_tools(Some(asked)).await {
            Ok(page) => page,
            Err(_) if connection.an_answer_was_too_long.load(SeqCst) => {
                return Err(Failure::ListTooLong);
            }
            Err(error) => return Err(error.into()),
        };
        let text = serde_json::to_vec(&page.tools).map_err(|_| Failure::Unusable)?;
        size += text.len();
        if size > MAX_LIST {
            return Err(Failure::ListTooLong);
        }
        tools.extend(page.tools);
        cursor = page.next_cursor;
        if cursor.is_none() {
            return Ok(tools);
        }
    }
    Err(Failure::ListTooLong)
}

// rmcp repeats parameters as headers only for tools that it has listed on the same connection.
pub async fn learn_headers(connection: &Connection) -> Result<(), Failure> {
    match timeout(PATIENCE, whole_list(connection)).await {
        Ok(listed) => listed.map(|_| ()),
        Err(_) => Err(Failure::Silent),
    }
}

pub async fn connect_for_one_call(clients: &Clients, login: &Login) -> Result<Connection, Failure> {
    let deadline = Instant::now() + PATIENCE;
    match open(clients, &login.url, &login.credential, MAX_MESSAGE).await {
        Ok(connection) => Ok(connection),
        Err(failure) => Err(look_closer(clients, &login.url, failure, deadline).await),
    }
}

// rmcp passes on no header of a 502, and a server can answer 502 itself.
async fn look_closer(clients: &Clients, url: &Url, failure: Failure, deadline: Instant) -> Failure {
    if !matches!(failure, Failure::ServerError(502)) {
        return failure;
    }
    match timeout_at(deadline, clients.silent_port_on_localhost(url)).await {
        Ok(Some(port)) => Failure::NothingOnLocalhost { port },
        _ => failure,
    }
}

async fn open(
    clients: &Clients,
    url: &Url,
    credential: &Credential,
    longest_answer: usize,
) -> Result<Connection, Failure> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url.as_str())
        .max_json_response_size(longest_answer)
        .max_sse_event_size(longest_answer)
        // rmcp would send a call again when the server has ended the session.
        .reinit_on_expired_session(false);
    match credential {
        Credential::Open => {}
        Credential::Key { header: None, key } => config = config.auth_header(key.expose_secret()),
        Credential::Key {
            header: Some(header),
            key,
        } => {
            let key = HeaderValue::from_str(key.expose_secret()).map_err(|_| Failure::Unusable)?;
            config = config.custom_headers(HashMap::from([(header.clone(), key)]));
        }
        Credential::SignIn(sign_in) => {
            config = config.auth_header(sign_in.tokens.access.expose_secret());
        }
    }
    let client = clients.for_server(url)?;
    let an_answer_was_too_long = Arc::<AtomicBool>::default();
    let (guard, in_use) = InUse::until_dropped();
    let noted = Arc::clone(&an_answer_was_too_long);
    let client = NotesTooLongAnswers::new(client.clone(), noted, in_use);
    let transport = StreamableHttpClientTransport::with_client(client, config);
    let transport = HidesSecrets::new(transport, url, credential);
    let mode = ClientLifecycleMode::Auto {
        preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        legacy_version: Some(ProtocolVersion::V_2025_11_25),
    };
    let opening = Listener::default().serve_with_lifecycle(transport, mode);
    match timeout(PATIENCE, opening).await {
        Ok(opened) => Ok(Connection {
            running: opened?,
            an_answer_was_too_long,
            _in_use: guard,
        }),
        Err(_) => Err(Failure::Silent),
    }
}

pub const NAME: &str = "MCP Trunk";

pub fn own_name() -> Implementation {
    Implementation::new("mcp-trunk", env!("CARGO_PKG_VERSION")).with_title(NAME)
}
