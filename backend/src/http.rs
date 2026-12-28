//! The addresses that the backend answers on, and the check of an app's key in front of each profile.

use crate::{
    proxy::{MAX_MESSAGE, OWN_PROBLEM, Profile, Proxy},
    store::Store,
};
use axum::{
    Router,
    extract::{Path, Request, State},
    http::{
        StatusCode,
        header::{AUTHORIZATION, WWW_AUTHENTICATE},
    },
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::get,
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::never::NeverSessionManager,
};
use std::sync::Arc;

pub fn router(store: Store) -> anyhow::Result<Router> {
    let proxy = Proxy::new(store.clone())?;
    let config = StreamableHttpServerConfig::default()
        // Only web pages send an origin, and none has any business here.
        .enforce_origin_validation()
        // Without sessions, a restart loses nothing.
        .with_legacy_session_mode(false)
        .with_max_request_body_bytes(MAX_MESSAGE);
    let sessions = Arc::new(NeverSessionManager::default());
    let mcp = StreamableHttpService::new(move || Ok(proxy.clone()), sessions, config);
    let router = Router::new()
        .route_service("/p/{profile}/mcp", mcp)
        .route_layer(from_fn_with_state(store.clone(), check_key))
        .route("/health", get(health))
        .with_state(store);
    Ok(router)
}

/// Lets a request through if it has the key of an app that may use the profile in its URL.
async fn check_key(
    State(store): State<Store>,
    Path(profile): Path<String>,
    mut request: Request,
    next: Next,
) -> Response {
    let key = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    let opens = match key {
        Some(key) => store.opens(&profile, key).await,
        None => Ok(false),
    };
    match opens {
        Ok(true) => {
            request.extensions_mut().insert(Profile(profile));
            next.run(request).await
        }
        Ok(false) => (StatusCode::UNAUTHORIZED, [(WWW_AUTHENTICATE, "Bearer")]).into_response(),
        // An app would take a 401 as "sign in again".
        Err(error) => unavailable(&error),
    }
}

async fn health(State(store): State<Store>) -> Response {
    match store.check().await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(error) => unavailable(&error),
    }
}

fn unavailable(error: &anyhow::Error) -> Response {
    tracing::error!("The database didn't answer: {error:#}");
    (StatusCode::SERVICE_UNAVAILABLE, OWN_PROBLEM).into_response()
}
