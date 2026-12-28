//! The check of an app's key in front of each profile.

use crate::{api::App, http::unavailable, store::hash};
use axum::{
    body::Bytes,
    extract::{Path, Request, State},
    http::{
        StatusCode,
        header::{AUTHORIZATION, WWW_AUTHENTICATE},
    },
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::sync::Arc;

/// The profile that the request's key opens. The check in front puts it on each request.
#[derive(Clone)]
pub struct Profile(pub String);

/// Who a request is from: `key-`, and the hash of the app's key.
#[derive(Clone, PartialEq)]
pub struct Caller(pub String);

/// Lets a request through if it has the key of an app that may use the profile in its URL.
pub async fn check(
    State(app): State<Arc<App>>,
    Path(profile): Path<String>,
    mut request: Request,
    next: Next,
) -> Response {
    let key = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    let Some(key) = key else {
        return refused();
    };
    let caller = Caller(format!("key-{:x}", Bytes::from(hash(key))));
    match app.store.opens(&profile, key).await {
        Ok(true) => {
            request.extensions_mut().insert(Profile(profile));
            request.extensions_mut().insert(caller);
            next.run(request).await
        }
        Ok(false) => refused(),
        // An app would take a 401 as "sign in again".
        Err(error) => unavailable(&error),
    }
}

fn refused() -> Response {
    (StatusCode::UNAUTHORIZED, [(WWW_AUTHENTICATE, "Bearer")]).into_response()
}
