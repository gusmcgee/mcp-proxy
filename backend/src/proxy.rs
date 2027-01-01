use crate::{api::App, callers::Profile, prompts, tools, upstream};
use axum::http::request::Parts;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, DiscoverResult, InitializeRequestParams,
        InitializeResult, ListToolsResult, PaginatedRequestParams, ServerCapabilities,
        ServerConfig,
    },
    service::RequestContext,
};
use std::sync::Arc;

const MOST_LOGINS_BEFORE_CLAUDE_CODE_CUTS_AT_2_KB: usize = 100;

#[derive(Clone)]
pub struct Proxy {
    app: Arc<App>,
}

impl Proxy {
    pub fn new(app: Arc<App>) -> Self {
        Self { app }
    }

    async fn instructions(
        &self,
        context: &RequestContext<RoleServer>,
    ) -> Result<Option<String>, ErrorData> {
        let logins = self.app.store.logins(profile(context)?).await;
        let logins = logins.map_err(failed_before_any_call)?;
        if logins.is_empty() {
            return Ok(None);
        }
        let shown: Vec<_> = logins
            .iter()
            .take(MOST_LOGINS_BEFORE_CLAUDE_CODE_CUTS_AT_2_KB)
            .map(|login| &*login.label)
            .collect();
        let more = match logins.len() - shown.len() {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        Ok(Some(format!(
            "Every tool's name starts with the login that it uses. The logins here are {}{more}.",
            shown.join(", ")
        )))
    }
}

impl ServerHandler for Proxy {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(upstream::own_name())
    }

    async fn initialize(
        &self,
        request: InitializeRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<InitializeResult, ErrorData> {
        let mut result = self.negotiate_initialize(&request)?;
        result.instructions = self.instructions(&context).await?;
        context.peer.set_peer_info(request);
        Ok(result)
    }

    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        let mut info = self.get_info();
        info.instructions = self.instructions(&context).await?;
        let versions = self.supported_protocol_versions().into_owned();
        Ok(DiscoverResult::from_server_info(versions, info))
    }

    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = tools::offered(&self.app, profile(&context)?).await;
        let tools = tools.map_err(failed_before_any_call)?;
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let found = tools::find(&self.app, profile(&context)?, &request.name).await?;
        prompts::call(&self.app, found, request, context).await
    }
}

pub fn profile(context: &RequestContext<RoleServer>) -> Result<&str, ErrorData> {
    let Profile(id) = found_by_the_check(context)?;
    Ok(id)
}

pub fn found_by_the_check<T: Send + Sync + 'static>(
    context: &RequestContext<RoleServer>,
) -> Result<&T, ErrorData> {
    let parts = context.extensions.get::<Parts>();
    let found = parts.and_then(|parts| parts.extensions.get());
    found.ok_or_else(|| {
        failed_before_any_call(anyhow::anyhow!(
            "a request has no {}",
            std::any::type_name::<T>()
        ))
    })
}

pub const OWN_PROBLEM: &str = "The proxy itself has a problem, or too much to do. No tool was called, so it's safe to try again. Its log says more.";

pub fn failed_before_any_call(error: anyhow::Error) -> ErrorData {
    tracing::error!("A request failed: {error:#}");
    ErrorData::internal_error(OWN_PROBLEM, None)
}
