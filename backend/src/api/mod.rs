//! What the dashboard uses, on a port of its own. Also everything that a request on either port needs.

pub mod apps;
pub mod password;
mod profiles;

use crate::{access::Access, settings::Addresses, store::Store};
use axum::{
    Json, Router,
    extract::{FromRequest, Request, State, rejection::JsonRejection},
    http::{
        HeaderValue, Method, StatusCode,
        header::{CACHE_CONTROL, ORIGIN},
    },
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
};
use serde::Serialize;
use std::sync::Arc;
use utoipa::{
    ToSchema,
    openapi::{Info, OpenApi},
};

pub struct App {
    pub store: Store,
    /// Opens the connections to servers.
    pub client: reqwest::Client,
    pub addresses: Addresses,
    pub access: Access,
    pub password: password::Password,
}

pub type Shared = State<Arc<App>>;

/// Why a request didn't work, as a sentence for the person.
pub struct Problem(pub StatusCode, pub String);

/// How a `Problem` is answered.
#[derive(Serialize, ToSchema)]
pub struct Refusal {
    error: String,
}

impl Problem {
    fn not_built() -> Self {
        Self(
            StatusCode::NOT_IMPLEMENTED,
            "This isn't built yet.".to_owned(),
        )
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(Refusal { error: self.1 })).into_response()
    }
}

/// When the proxy can't do its own part, such as reach its database. The reason is only for the log.
impl From<anyhow::Error> for Problem {
    fn from(error: anyhow::Error) -> Self {
        tracing::error!("A request from the dashboard failed: {error:#}");
        let sentence =
            "The proxy has a problem. Try again in a moment. If it stays, its log says why.";
        Self(StatusCode::SERVICE_UNAVAILABLE, sentence.to_owned())
    }
}

/// The body of a request. A wrong one is refused with a `Problem`.
#[derive(FromRequest)]
#[from_request(via(Json), rejection(Problem))]
pub struct Body<T>(pub T);

impl From<JsonRejection> for Problem {
    fn from(rejection: JsonRejection) -> Self {
        // The full reason can repeat what was sent, such as a password.
        let sentence = "The page sent something that can't be used. Reload it and try again.";
        Self(rejection.status(), sentence.to_owned())
    }
}

pub fn router(app: Arc<App>) -> Router {
    let behind = profiles::routes()
        .merge(apps::routes())
        .route_layer(from_fn_with_state(app.clone(), password::signed_in));
    let (router, _) = password::routes().merge(behind).split_for_parts();
    router
        .fallback(async || Problem(StatusCode::NOT_FOUND, "There's nothing here.".to_owned()))
        .layer(from_fn_with_state(app.clone(), check_page))
        .with_state(app)
}

/// Describes every request, so the dashboard's types can be made from it.
pub fn description() -> OpenApi {
    let routes = password::routes()
        .merge(profiles::routes())
        .merge(apps::routes());
    let mut description = routes.into_openapi();
    description.info = Info::new("mcp-proxy", env!("CARGO_PKG_VERSION"));
    description
}

/// Lets only the dashboard's own pages change something, and keeps answers out of the browser's cache.
async fn check_page(State(app): Shared, request: Request, next: Next) -> Response {
    let reads = [Method::GET, Method::HEAD].contains(request.method());
    let origin = request.headers().get(ORIGIN);
    let mut response = if reads || origin.is_some_and(|it| *it == *app.addresses.dashboard) {
        next.run(request).await
    } else {
        let sentence = "Only the dashboard's own pages can change something.";
        Problem(StatusCode::FORBIDDEN, sentence.to_owned()).into_response()
    };
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
