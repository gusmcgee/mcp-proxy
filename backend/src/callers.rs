use crate::{access, api::App, http::unavailable, store::hash};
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

#[derive(Clone)]
pub struct Profile(pub String);

#[derive(Clone, PartialEq)]
pub struct Caller(pub String);

pub async fn check(
    State(app): State<Arc<App>>,
    Path(profile): Path<String>,
    mut request: Request,
    next: Next,
) -> Response {
    let key = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok()?.split_once(' '))
        .and_then(|(kind, key)| kind.eq_ignore_ascii_case("bearer").then_some(key));
    let caller = match key {
        Some(key) => caller(&app, &profile, key).await,
        None => Ok(None),
    };
    match caller {
        Ok(Some(caller)) => {
            request.extensions_mut().insert(Profile(profile));
            request.extensions_mut().insert(caller);
            next.run(request).await
        }
        Ok(None) => {
            let header = (WWW_AUTHENTICATE, access::www_authenticate(&app, &profile));
            (StatusCode::UNAUTHORIZED, [header]).into_response()
        }
        Err(error) => unavailable(&error),
    }
}

async fn caller(app: &App, profile: &str, key: &str) -> anyhow::Result<Option<Caller>> {
    if let Some(id) = app.store.verify(profile, key).await? {
        return Ok(Some(Caller(id)));
    }
    let opens = app.store.opens(profile, key).await?;
    Ok(opens.then(|| Caller(format!("key-{:x}", Bytes::from(hash(key))))))
}
