//! Sends each tool call to the server of the login that it names, with that login's key.
//!
//! Nothing about a login is kept between requests, so there is nothing to mix up.

use crate::{api::App, callers::Profile, prompts, store::Login, upstream};
use axum::http::request::Parts;
use futures_util::future::join_all;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, ListToolsResult, PaginatedRequestParams,
        ServerCapabilities, ServerConfig, Tool,
    },
    service::RequestContext,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct Proxy {
    app: Arc<App>,
    /// Held while reading the tools of logins that nobody has listed yet, one lock for each profile.
    reading: Arc<Mutex<HashMap<String, Arc<Mutex<()>>>>>,
    /// Logins whose server didn't answer when it was last asked, and what was wrong.
    silent: Arc<Mutex<HashMap<String, (Instant, String)>>>,
}

/// How long a call doesn't ask a server again that just didn't answer. Listing the tools always asks.
const REST: Duration = Duration::from_secs(30);

impl Proxy {
    pub fn new(app: Arc<App>) -> Self {
        Self {
            app,
            reading: Arc::default(),
            silent: Arc::default(),
        }
    }

    /// What `Store::find` finds, after reading the lists that nobody has read yet.
    async fn route(&self, profile: &str, name: &str) -> Result<(Login, String, bool), ErrorData> {
        let store = &self.app.store;
        let find = async || store.find(profile, name).await.map_err(own_problem);
        if let Some(found) = find().await? {
            return Ok(found);
        }
        // An app may call before anyone has listed anything. One request at a time reads the missing lists,
        // so hundreds of first calls read each of them once.
        let reading = {
            let mut all = self.reading.lock().await;
            all.entry(profile.to_owned()).or_default().clone()
        };
        let _reading = reading.lock().await;
        if let Some(found) = find().await? {
            return Ok(found);
        }
        let mut logins = store.logins(profile).await.map_err(own_problem)?;
        logins.retain(|login| !login.tools_read);
        let mut silent = self.silent.lock().await.clone();
        silent.retain(|label, (asked, _)| {
            asked.elapsed() < REST && logins.iter().any(|login| login.label == *label)
        });
        logins.retain(|login| !silent.contains_key(&login.label));
        let lists = self.read(&logins).await?;
        if let Some(found) = find().await? {
            return Ok(found);
        }
        // It may be a tool of a login whose list couldn't be read.
        let failures = lists.iter().filter_map(|list| list.as_ref().err());
        let failures = failures.map(|failure| failure.message.to_string());
        let message = failures
            .chain(silent.into_values().map(|(_, why)| why))
            .fold(
                format!("No single login has a tool called {name:?}."),
                |message, failure| format!("{message} {failure}"),
            );
        Err(ErrorData::invalid_params(message, None))
    }

    /// Asks the servers of these logins for their tools, all at the same time, and saves what calls need.
    async fn read(&self, logins: &[Login]) -> Result<Vec<Result<Vec<Tool>, ErrorData>>, ErrorData> {
        let ask = |login| upstream::list(&self.app.client, login);
        let lists = join_all(logins.iter().map(ask)).await;
        for (login, list) in logins.iter().zip(&lists) {
            match list {
                Ok(tools) => {
                    self.silent.lock().await.remove(&login.label);
                    let tools: Vec<_> = tools.iter().map(upstream::to_save).collect();
                    let saved = self.app.store.save_tools(login.id, &tools).await;
                    saved.map_err(own_problem)?;
                }
                Err(failure) => {
                    let why = (Instant::now(), failure.message.to_string());
                    self.silent.lock().await.insert(login.label.clone(), why);
                }
            }
        }
        Ok(lists)
    }
}

impl ServerHandler for Proxy {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(upstream::own_name())
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let profile = profile(&context)?;
        let logins = self.app.store.logins(profile).await.map_err(own_problem)?;
        let lists = self.read(&logins).await?;

        let shared = self.app.store.shared_names(profile).await;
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
        let found = self.route(profile(&context)?, &request.name).await?;
        prompts::call(&self.app.client, found, request, context).await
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

/// What an app hears when the proxy can't do its own part. That's all done before it calls a tool.
///
/// When more requests come than it can handle, they wait for their turn at the database. After 5 seconds they get this.
pub const OWN_PROBLEM: &str = "The proxy itself has a problem, or too much to do. No tool was called, so it's safe to try again. Its log says more.";

fn own_problem(error: anyhow::Error) -> ErrorData {
    tracing::error!("A request failed: {error:#}");
    ErrorData::internal_error(OWN_PROBLEM, None)
}
