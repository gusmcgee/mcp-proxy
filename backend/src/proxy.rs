use crate::{
    api::App,
    callers::Profile,
    prompts,
    store::{Login, Route},
    upstream,
};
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
use std::{collections::HashSet, sync::Arc};
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct Proxy {
    app: Arc<App>,
    reading_missing_lists: Arc<Mutex<()>>,
}

impl Proxy {
    pub fn new(app: Arc<App>) -> Self {
        Self {
            app,
            reading_missing_lists: Arc::default(),
        }
    }

    async fn route(&self, profile: &str, name: &str) -> Result<Route, ErrorData> {
        let store = &self.app.store;
        let find = async || {
            store
                .find(profile, name)
                .await
                .map_err(failed_before_any_call)
        };
        if let Some(found) = find().await? {
            return Ok(found);
        }
        let _one_request_at_a_time = self.reading_missing_lists.lock().await;
        if let Some(found) = find().await? {
            return Ok(found);
        }
        let mut logins = store
            .logins(profile)
            .await
            .map_err(failed_before_any_call)?;
        logins.retain(|login| !login.tools_read);
        let lists = self.read_and_save_tools(&logins).await?;
        if let Some(found) = find().await? {
            return Ok(found);
        }
        let unreadable_lists = lists.iter().filter_map(|list| list.as_ref().err());
        let message = unreadable_lists.fold(
            format!("No single login has a tool called {name:?}."),
            |message, failure| format!("{message} {}", failure.message),
        );
        Err(ErrorData::invalid_params(message, None))
    }

    async fn read_and_save_tools(
        &self,
        logins: &[Login],
    ) -> Result<Vec<Result<Vec<Tool>, ErrorData>>, ErrorData> {
        let ask = |login| upstream::list(&self.app.client, login);
        let lists = join_all(logins.iter().map(ask)).await;
        for (login, list) in logins.iter().zip(&lists) {
            if let Ok(tools) = list {
                let tools: Vec<_> = tools.iter().map(upstream::to_save).collect();
                let saved = self.app.store.replace_tools(login.id, &tools).await;
                saved.map_err(failed_before_any_call)?;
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
        let logins = self
            .app
            .store
            .logins(profile)
            .await
            .map_err(failed_before_any_call)?;
        let lists = self.read_and_save_tools(&logins).await?;

        let shared = self.app.store.shared_names(profile).await;
        let mut taken: HashSet<_> = shared
            .map_err(failed_before_any_call)?
            .into_iter()
            .collect();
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
        None => Err(failed_before_any_call(anyhow::anyhow!(
            "a request has no profile"
        ))),
    }
}

pub const OWN_PROBLEM: &str = "The proxy itself has a problem, or too much to do. No tool was called, so it's safe to try again. Its log says more.";

fn failed_before_any_call(error: anyhow::Error) -> ErrorData {
    tracing::error!("A request failed: {error:#}");
    ErrorData::internal_error(OWN_PROBLEM, None)
}
