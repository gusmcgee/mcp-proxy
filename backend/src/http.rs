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
        .merge(access::routes())
        .layer(from_fn_with_state(
            app.clone(),
            refuse_web_pages_and_other_names,
        ))
        .with_state(app)
}

async fn refuse_web_pages_and_other_names(
    State(app): State<Arc<App>>,
    request: Request,
    next: Next,
) -> Response {
    let refuse = |reason: &'static str| (StatusCode::FORBIDDEN, reason).into_response();
    if request.headers().contains_key(ORIGIN) {
        return refuse("Web pages can't use this address.");
    }
    let own_health_check = asks_for(&request, "127.0.0.1") && request.uri().path() == "/health";
    if asks_for(&request, &app.addresses.name) || own_health_check {
        next.run(request).await
    } else {
        refuse("This only answers at its public address.")
    }
}

pub fn asks_for(request: &Request, name: &str) -> bool {
    let host = match request.headers().get(HOST) {
        Some(host) => host.to_str().ok().and_then(|host| host.parse().ok()),
        // HTTP/2 requests have no `Host` header. Their `:authority` is in the URI.
        None => request.uri().authority().cloned(),
    };
    host.is_some_and(|host: Authority| host.host().eq_ignore_ascii_case(name))
}

async fn health(State(app): State<Arc<App>>) -> Response {
    match app.store.check().await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(error) => unavailable(&error),
    }
}

pub fn unavailable(error: &anyhow::Error) -> Response {
    tracing::error!("A request failed: {error:#}");
    (StatusCode::SERVICE_UNAVAILABLE, OWN_PROBLEM).into_response()
}
