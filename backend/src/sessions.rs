//! The service behind the profiles' URLs.

use crate::{api::App, proxy::Proxy, upstream::MAX_MESSAGE};
use axum::Router;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use std::sync::Arc;

pub fn service(app: &Arc<App>) -> Router<Arc<App>> {
    let proxy = Proxy::new(app.clone());
    let config = StreamableHttpServerConfig::default()
        // Only web pages send an origin, and none has any business here.
        .enforce_origin_validation()
        .with_allowed_hosts([&app.addresses.name])
        // Without sessions, a restart loses nothing.
        .with_legacy_session_mode(false)
        .with_max_request_body_bytes(MAX_MESSAGE);
    let sessions = Arc::new(NeverSessionManager::default());
    let mcp = StreamableHttpService::new(move || Ok(proxy.clone()), sessions, config);
    Router::new().route_service("/p/{profile}/mcp", mcp)
}

/// Deletes what has expired.
pub async fn tidy(_: &App) -> anyhow::Result<()> {
    Ok(())
}
