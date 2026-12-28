//! A call to a server's tool, with everything that the server wants to know before it answers.

use crate::{
    store::Login,
    upstream::{connect, failed, never_connected, unanswered, unreachable},
};
use rmcp::{
    ErrorData, RoleServer,
    model::{CallToolRequestParams, CallToolResponse, ClientCapabilities},
    service::{RequestContext, ServiceError},
};

/// What the proxy tells a server that it can do for it.
pub fn capabilities() -> ClientCapabilities {
    ClientCapabilities::default()
}

/// Calls what the login's server calls `tool`, for an app's request.
pub async fn call(
    client: &reqwest::Client,
    login: &Login,
    tool: String,
    request: CallToolRequestParams,
    _: RequestContext<RoleServer>,
) -> Result<CallToolResponse, ErrorData> {
    let connection = connect(client, login).await?;
    let mut call = CallToolRequestParams::new(tool);
    call.arguments = request.arguments;
    match connection.call_tool_once(call).await {
        Ok(answer @ CallToolResponse::Complete(_)) => Ok(answer),
        // It wants something first that apps aren't asked for yet.
        Ok(_) => Err(failed(login)),
        Err(ServiceError::McpError(error)) => Err(error),
        Err(ServiceError::TransportSend(error)) if never_connected(&error) => {
            Err(unreachable(login))
        }
        Err(error) if error.auth_challenge().is_some() => Err(failed(login)),
        Err(_) => Err(unanswered(login)),
    }
}
