mod clients;
mod failure;
mod kept;
mod listener;
mod odd_answers;
mod questions;
mod secrets;
mod versions;

use crate::store::{Credential, Login, Store};
use listener::Listener;
use odd_answers::{CatchesOddAnswers, EndsUseWhenDropped, InUse, Noted, SeparateStream};
use questions::{AsWritten, KeepsQuestions};
use reqwest::header::HeaderValue;
use rmcp::{
    RoleClient,
    model::{
        DEFAULT_LIST_ALL_MAX_PAGES, Implementation, PaginatedRequestParams, ProtocolVersion, Tool,
    },
    service::{ClientLifecycleMode, ClientServiceExt, RunningService},
    transport::{
        StreamableHttpClientTransport, common::client_side_sse::ExponentialBackoff,
        streamable_http_client::StreamableHttpClientTransportConfig,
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
use tokio::{
    sync::watch,
    time::{Instant, timeout, timeout_at},
};
use url::Url;
use versions::{NotOpened, open_in_either};

pub use clients::{Clients, NotAllowed, is_localhost};
pub use failure::{
    FORWARDER_GONE, Failure, GOT_AN_ERROR, LOST_THE_CONNECTION, explain_failed_list,
    explain_failure, in_brackets, never_connected, nothing_answers, unanswered, unusable,
};
pub use kept::{KeptConnections, Place};
pub use listener::{Heard, Question, Sent, cancel};
pub use questions::ASKS;

const MAX_LIST: usize = 2 * 1024 * 1024;

const LONGEST_PAUSE_WITHOUT_A_STREAM: Duration = Duration::from_secs(2);

pub const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Speaks {
    Old,
    New,
}

pub struct Connection {
    running: RunningService<RoleClient, Listener>,
    speaks: Speaks,
    separate_stream: watch::Sender<SeparateStream>,
    credential: watch::Sender<Credential>,
    an_error_named_no_request: Arc<AtomicBool>,
    noted: Noted,
    _in_use: EndsUseWhenDropped,
}

impl Connection {
    pub fn use_renewed_access(&self, login: &Login) {
        self.credential.send_replace(login.credential.clone());
    }

    fn an_error_named_no_request(&self) -> bool {
        self.an_error_named_no_request.load(SeqCst)
    }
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
    known: Option<Speaks>,
) -> Result<(Vec<Tool>, Speaks), Failure> {
    let deadline = Instant::now() + PATIENCE;
    let config = StreamableHttpClientTransportConfig::with_uri(url.as_str())
        .max_json_response_size(MAX_LIST)
        .max_sse_event_size(MAX_LIST);
    let open = |version| {
        let config = config.clone();
        open(clients, url, credential, config, false, version, deadline)
    };
    let list = async {
        let (connection, speaks) = open_in_either(Speaks::New, known, open).await?;
        let listed = timeout_at(deadline, whole_list(&connection)).await;
        Ok((listed.unwrap_or(Err(Failure::Silent))?, speaks))
    };
    let (mut tools, speaks) = match list.await {
        Ok(found) => found,
        Err(failure) => return Err(look_closer(clients, url, failure, deadline).await),
    };
    tools.retain(|tool| Store::can_hold(&tool.name));
    Ok((tools, speaks))
}

async fn whole_list(connection: &Connection) -> Result<Vec<Tool>, Failure> {
    let (mut tools, mut size, mut cursor) = (Vec::new(), 0, None);
    for _ in 0..DEFAULT_LIST_ALL_MAX_PAGES {
        let asked = PaginatedRequestParams::default().with_cursor(cursor);
        let page = match connection.list_tools(Some(asked)).await {
            Ok(page) => page,
            Err(_) if connection.noted.any_too_large() => return Err(Failure::ListTooLong),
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
    if connection.speaks == Speaks::Old {
        return Ok(());
    }
    match timeout(PATIENCE, whole_list(connection)).await {
        Ok(listed) => listed.map(|_| ()),
        Err(_) => Err(Failure::Silent),
    }
}

pub async fn connect(
    clients: &Clients,
    login: &Login,
    shows_forms: bool,
) -> Result<Connection, Failure> {
    let deadline = Instant::now() + PATIENCE;
    let (url, credential) = (&login.url, &login.credential);
    let config = StreamableHttpClientTransportConfig::with_uri(url.as_str());
    let open = |version| {
        let shows = shows_forms && version == Speaks::Old;
        let config = config.clone();
        open(clients, url, credential, config, shows, version, deadline)
    };
    let first = login.speaks.unwrap_or(Speaks::New);
    match open_in_either(first, Some(first), open).await {
        Ok((connection, _)) => Ok(connection),
        Err(failure) => Err(look_closer(clients, &login.url, failure, deadline).await),
    }
}

// rmcp passes on no header of a 502, and a server can answer 502 itself.
async fn look_closer(clients: &Clients, url: &Url, failure: Failure, deadline: Instant) -> Failure {
    if !matches!(
        failure,
        Failure::ServerError(Some(502)) | Failure::Unreachable
    ) {
        return failure;
    }
    let on_localhost = timeout_at(deadline, clients.failure_on_localhost(url));
    on_localhost.await.ok().flatten().unwrap_or(failure)
}

async fn open(
    clients: &Clients,
    url: &Url,
    credential: &Credential,
    config: StreamableHttpClientTransportConfig,
    shows_forms: bool,
    version: Speaks,
    deadline: Instant,
) -> Result<Connection, NotOpened> {
    // rmcp would send a call again when the server has ended the session.
    let mut config = config.reinit_on_expired_session(false);
    match credential {
        Credential::Open => {}
        Credential::Key { header: None, key } => config = config.auth_header(key.expose_secret()),
        Credential::Key {
            header: Some(header),
            key,
        } => {
            let key = HeaderValue::from_str(key.expose_secret())
                .map_err(|_| NotOpened::InAnyVersion(Failure::Unusable))?;
            config = config.custom_headers(HashMap::from([(header.clone(), key)]));
        }
        Credential::SignIn(sign_in) => {
            config = config.auth_header(sign_in.tokens.access.expose_secret());
        }
    }
    let mut listens_again = ExponentialBackoff::default();
    listens_again.max_delay = Some(LONGEST_PAUSE_WITHOUT_A_STREAM);
    config.retry_config = Arc::new(listens_again);
    let client = clients.for_server(url).map_err(NotOpened::InAnyVersion)?;
    let noted = Noted::default();
    let (guard, in_use) = InUse::until_dropped();
    let an_error_named_no_request = Arc::<AtomicBool>::default();
    let (separate_stream, _) = watch::channel(SeparateStream::NotOpenYet);
    let (credential, _) = watch::channel(credential.clone());
    let as_written = AsWritten::default();
    let client = CatchesOddAnswers::new(
        client.clone(),
        noted.clone(),
        Arc::clone(&an_error_named_no_request),
        separate_stream.clone(),
        credential.subscribe(),
        as_written.clone(),
        in_use,
    );
    let transport = KeepsQuestions {
        transport: StreamableHttpClientTransport::with_client(client, config),
        as_written,
    };
    let transport = HidesSecrets::new(transport, url, credential.subscribe());
    let mode = match version {
        Speaks::New => ClientLifecycleMode::Discover {
            preferred_versions: vec![ProtocolVersion::V_2026_07_28],
        },
        Speaks::Old => ClientLifecycleMode::Initialize,
    };
    let opening = Listener::new(shows_forms).serve_with_lifecycle(transport, mode);
    match timeout_at(deadline, opening).await {
        Ok(opened) => Ok(Connection {
            running: opened?,
            speaks: version,
            separate_stream,
            credential,
            an_error_named_no_request,
            noted,
            _in_use: guard,
        }),
        Err(_) => Err(NotOpened::InThisOne(Failure::Silent)),
    }
}

pub const NAME: &str = "MCP Trunk";

pub fn own_name() -> Implementation {
    Implementation::new("mcp-trunk", env!("CARGO_PKG_VERSION")).with_title(NAME)
}
