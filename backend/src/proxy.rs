//! Sends each tool call to the server of the login that it names, with that login's key.
//!
//! Nothing about a login is kept between requests, so there is nothing to mix up.

use crate::store::{Login, Store};
use anyhow::Context;
use axum::http::{StatusCode, request::Parts};
use futures_util::future::join_all;
use reqwest::redirect::{Action, Attempt, Policy};
use rmcp::{
    ErrorData, RoleClient, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, ClientCapabilities, ClientConfig, Implementation,
        ListToolsResult, PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig,
        Tool,
    },
    service::{
        ClientInitializeError, ClientLifecycleMode, ClientServiceExt, RequestContext,
        RunningService, ServiceError,
    },
    transport::{
        DynamicTransportError, StreamableHttpClientTransport,
        streamable_http_client::{StreamableHttpClientTransportConfig, StreamableHttpError},
    },
};
use rustls::{client::Resumption, crypto::aws_lc_rs::default_provider};
use rustls_platform_verifier::BuilderVerifierExt;
use secrecy::ExposeSecret;
use std::{collections::HashSet, sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::timeout};

/// The largest message in either direction. An attachment easily passes the library's own 4 MB.
pub const MAX_MESSAGE: usize = 32 * 1024 * 1024;

/// How long a server may take to accept a connection, or to list its tools.
const PATIENCE: Duration = Duration::from_secs(10);

/// The profile that the request's key opens. The check in front puts it on each request.
#[derive(Clone)]
pub struct Profile(pub String);

#[derive(Clone)]
pub struct Proxy {
    store: Store,
    client: reqwest::Client,
    /// Held while reading the tools of logins that nobody has listed yet.
    reading: Arc<Mutex<()>>,
}

type Connection = RunningService<RoleClient, ClientConfig>;

impl Proxy {
    pub fn new(store: Store) -> anyhow::Result<Self> {
        Ok(Self {
            store,
            client: client()?,
            reading: Arc::default(),
        })
    }

    /// The login that a call to `name` goes to, and what its server calls that tool.
    async fn route(&self, profile: &str, name: &str) -> Result<(Login, String), ErrorData> {
        let find = async || self.store.find(profile, name).await.map_err(own_problem);
        if let Some(found) = find().await? {
            return Ok(found);
        }
        // An app may call before anyone has listed anything. One request at a time reads the missing lists,
        // so hundreds of first calls read each of them once.
        let _reading = self.reading.lock().await;
        if let Some(found) = find().await? {
            return Ok(found);
        }
        let mut logins = self.store.logins(profile).await.map_err(own_problem)?;
        logins.retain(|login| !login.tools_read);
        let lists = self.read(&logins).await?;
        if let Some(found) = find().await? {
            return Ok(found);
        }
        // It may be a tool of a login whose list couldn't be read.
        let failures = lists.iter().filter_map(|list| list.as_ref().err());
        let message = failures.fold(
            format!("No single login has a tool called {name:?}."),
            |message, failure| format!("{message} {}", failure.message),
        );
        Err(ErrorData::invalid_params(message, None))
    }

    /// Asks the servers of these logins for their tools, all at the same time, and saves the names.
    async fn read(&self, logins: &[Login]) -> Result<Vec<Result<Vec<Tool>, ErrorData>>, ErrorData> {
        let lists = join_all(logins.iter().map(|login| list(&self.client, login))).await;
        for (login, list) in logins.iter().zip(&lists) {
            if let Ok(tools) = list {
                let names: Vec<_> = tools.iter().map(|tool| tool.name.to_string()).collect();
                let saved = self.store.save_tools(login.id, &names).await;
                saved.map_err(own_problem)?;
            }
        }
        Ok(lists)
    }
}

impl ServerHandler for Proxy {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(own_name())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let profile = profile(&context)?;
        let logins = self.store.logins(profile).await.map_err(own_problem)?;
        let lists = self.read(&logins).await?;

        let shared = self.store.shared_names(profile).await;
        let mut taken: HashSet<_> = shared.map_err(own_problem)?.into_iter().collect();
        let mut tools = Vec::new();
        for (login, list) in logins.iter().zip(lists) {
            for mut tool in list.unwrap_or_default() {
                let name = format!("{}__{}", login.label, tool.name);
                if taken.insert(name.clone()) {
                    tool.name = name.into();
                    tools.push(tool);
                } else {
                    tracing::warn!("Left out a tool, because {name:?} is the name of several.");
                }
            }
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let (login, tool) = self.route(profile(&context)?, &request.name).await?;
        let connection = connect(&self.client, &login).await?;
        let mut call = CallToolRequestParams::new(tool);
        call.arguments = request.arguments;
        match connection.call_tool_once(call).await {
            Ok(answer @ CallToolResponse::Complete(_)) => Ok(answer),
            // It wants something first that apps aren't asked for yet.
            Ok(_) => Err(failed(&login)),
            Err(ServiceError::McpError(error)) => Err(error),
            Err(ServiceError::TransportSend(error)) if never_connected(&error) => {
                Err(unreachable(&login))
            }
            Err(error) if error.auth_challenge().is_some() => Err(failed(&login)),
            Err(_) => Err(unanswered(&login)),
        }
    }
}

fn profile(context: &RequestContext<RoleServer>) -> Result<&str, ErrorData> {
    let parts = context.extensions.get::<Parts>();
    let profile = parts.and_then(|parts| parts.extensions.get::<Profile>());
    match profile {
        Some(Profile(id)) => Ok(id),
        None => Err(own_problem(anyhow::anyhow!("a request has no profile"))),
    }
}

/// What opens every connection. The system's certificates are all that logins share through it.
///
/// Reading those is slow and holds up everything else, so it happens only once.
fn client() -> anyhow::Result<reqwest::Client> {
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
async fn list(client: &reqwest::Client, login: &Login) -> Result<Vec<Tool>, ErrorData> {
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
async fn connect(client: &reqwest::Client, login: &Login) -> Result<Connection, ErrorData> {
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
    let own = ClientConfig::new(ClientCapabilities::default(), own_name());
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
fn never_connected(error: &DynamicTransportError) -> bool {
    matches!(
        error.error.downcast_ref(),
        Some(StreamableHttpError::<reqwest::Error>::Client(error)) if error.is_connect()
    )
}

fn own_name() -> Implementation {
    Implementation::new("mcp-proxy", env!("CARGO_PKG_VERSION"))
}

// What an app hears when a call doesn't work out. The library's own errors can hold the server's whole URL or parts of
// its answer, and either can hold a key, so they aren't passed on or logged.

fn unreachable(login: &Login) -> ErrorData {
    explain(format!(
        "The server of the login {:?} can't be reached.",
        login.label
    ))
}

fn failed(login: &Login) -> ErrorData {
    explain(format!("The login {:?} didn't work.", login.label))
}

fn unanswered(login: &Login) -> ErrorData {
    explain(format!(
        "The login {:?} didn't answer, so it isn't known whether the call went through.",
        login.label
    ))
}

fn explain(message: String) -> ErrorData {
    tracing::warn!("{message}");
    ErrorData::internal_error(message, None)
}

/// What an app hears when the proxy can't do its own part. That's all done before it calls a tool.
///
/// When more requests come than it can handle, they wait for their turn at the database. After 5 seconds they get this.
pub const OWN_PROBLEM: &str = "The proxy itself has a problem, or too much to do. No tool was called, so it's safe to try again. Its log says more.";

fn own_problem(error: anyhow::Error) -> ErrorData {
    tracing::error!("A request failed: {error:#}");
    ErrorData::internal_error(OWN_PROBLEM, None)
}
