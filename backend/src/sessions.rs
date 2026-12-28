//! The service behind the profiles' URLs, and who may use which session.
//!
//! Apps on the newest version have no sessions. Older ones need one, because a server's question only reaches them as a
//! request of our own.

use crate::{api::App, callers::Caller, http::unavailable, proxy::Proxy, upstream::MAX_MESSAGE};
use axum::{
    Extension, Router,
    extract::{Request, State},
    http::{HeaderValue, StatusCode},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use std::sync::Arc;

const SESSION: &str = "mcp-session-id";

pub fn service(app: &Arc<App>) -> Router<Arc<App>> {
    let proxy = Proxy::new(app.clone());
    let mut config = StreamableHttpServerConfig::default()
        // Only web pages send an origin, and none has any business here.
        .enforce_origin_validation()
        .with_allowed_hosts([&app.addresses.name])
        .with_legacy_session_mode(true)
        .with_max_request_body_bytes(MAX_MESSAGE);
    // It continues a session from there after a restart, or when the app was silent for a while.
    config.session_store = Some(Arc::new(app.store.clone()));
    let sessions = Arc::new(LocalSessionManager::default());
    let mcp = StreamableHttpService::new(move || Ok(proxy.clone()), sessions, config);
    Router::new()
        .route_service("/p/{profile}/mcp", mcp)
        .route_layer(from_fn_with_state(app.clone(), check))
}

/// Lets a request use a session only if its app opened it. The library doesn't check that.
async fn check(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<Caller>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(id) = request.headers().get(SESSION) {
        return match app.store.use_app_session(text(id), &caller).await {
            Ok(true) => next.run(request).await,
            Ok(false) => (StatusCode::NOT_FOUND, "There's no such session.").into_response(),
            Err(error) => unavailable(&error),
        };
    }
    let response = next.run(request).await;
    // The app doesn't know a new session's ID before it gets this answer.
    if let Some(id) = response.headers().get(SESSION) {
        match app.store.give_app_session(text(id), &caller).await {
            Ok(true) => (),
            Ok(false) => return unavailable(&anyhow::anyhow!("a new session wasn't saved")),
            Err(error) => return unavailable(&error),
        }
    }
    response
}

/// Every ID is plain text. Anything else is none.
fn text(id: &HeaderValue) -> &str {
    id.to_str().unwrap_or_default()
}

/// Deletes what has expired.
pub async fn tidy(app: &App) -> anyhow::Result<()> {
    app.store.delete_expired_app_sessions().await
}
