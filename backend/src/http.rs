//! The addresses that the backend answers on for apps.

use crate::{access, api::App, callers, proxy::OWN_PROBLEM, sessions};
use axum::{
    Router,
    extract::{Request, State},
    http::{
        StatusCode,
        header::{HOST, ORIGIN},
        uri::Authority,
    },
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
    routing::get,
};
use std::sync::Arc;

pub fn router(app: Arc<App>) -> Router {
    sessions::service(&app)
        .route_layer(from_fn_with_state(app.clone(), callers::check))
        .route("/health", get(health))
        .merge(access::routes(&app))
        // In front of everything, also of what doesn't exist.
        .layer(from_fn_with_state(app.clone(), check_address))
        .with_state(app)
}

/// Lets a request through if it's for the public name and doesn't come from a web page.
///
/// Otherwise a page could reach this through the browser of someone on the same network, even under a name of its own.
async fn check_address(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let refuse = |reason: &'static str| (StatusCode::FORBIDDEN, reason).into_response();
    if request.headers().contains_key(ORIGIN) {
        return refuse("Web pages can't use this address.");
    }
    let host = match request.headers().get(HOST) {
        Some(host) => host.to_str().ok().and_then(|host| host.parse().ok()),
        // HTTP/2 has it here instead.
        None => request.uri().authority().cloned(),
    };
    let is = |name: &str| {
        host.as_ref()
            .is_some_and(|host: &Authority| host.host().eq_ignore_ascii_case(name))
    };
    // The container asks itself for its health, without knowing the public name.
    if is(&app.addresses.name) || (is("127.0.0.1") && request.uri().path() == "/health") {
        next.run(request).await
    } else {
        refuse("This only answers at its public address.")
    }
}

async fn health(State(app): State<Arc<App>>) -> Response {
    match app.store.check().await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(error) => unavailable(&error),
    }
}

pub fn unavailable(error: &anyhow::Error) -> Response {
    tracing::error!("The database didn't answer: {error:#}");
    (StatusCode::SERVICE_UNAVAILABLE, OWN_PROBLEM).into_response()
}
