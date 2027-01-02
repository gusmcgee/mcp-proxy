use crate::{
    api::App,
    callers::Profile,
    instructions, prompts,
    store::Login,
    tools,
    upstream::{self, Speaks},
};
use axum::http::request::Parts;
use rmcp::{
    ErrorData, RoleServer, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, DiscoverRequestMethod, DiscoverResult,
        InitializeRequestParams, InitializeResult, ListToolsResult, PaginatedRequestParams,
        ServerCapabilities, ServerConfig,
    },
    service::RequestContext,
};
use std::sync::Arc;

#[derive(Clone)]
pub struct Proxy {
    app: Arc<App>,
}

impl Proxy {
    pub fn new(app: Arc<App>) -> Self {
        Self { app }
    }

    async fn logins(&self, context: &RequestContext<RoleServer>) -> Result<Vec<Login>, ErrorData> {
        let logins = self.app.store.logins(profile(context)?).await;
        logins.map_err(failed_before_any_call)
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
        result.instructions = instructions(&self.logins(&context).await?);
        context.peer.set_peer_info(request);
        Ok(result)
    }

    async fn discover(
        &self,
        context: RequestContext<RoleServer>,
    ) -> Result<DiscoverResult, ErrorData> {
        let logins = self.logins(&context).await?;
        if logins.iter().any(|login| login.speaks == Some(Speaks::Old)) {
            return Err(ErrorData::method_not_found::<DiscoverRequestMethod>());
        }
        let mut info = self.get_info();
        info.instructions = instructions(&logins);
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

fn instructions(logins: &[Login]) -> Option<String> {
    (!logins.is_empty()).then(|| instructions::about(logins))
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
