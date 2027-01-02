pub mod apps;
mod calls;
pub mod logins;
pub mod password;
mod profiles;
mod sign_ins;
mod tools;

use crate::{
    calls::Calls,
    http::asks_for,
    settings::Addresses,
    signin::access::ServerAccess,
    signin::flow::SignIns,
    store::{Login, LoginProblem, Reason, Store},
    tools::ToolLists,
    upstream::{Clients, KeptConnections, NAME},
};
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
use utoipa_axum::router::OpenApiRouter;

pub struct App {
    pub store: Store,
    pub clients: Clients,
    pub addresses: Addresses,
    pub password: password::Password,
    pub lists: ToolLists,
    pub sign_ins: SignIns,
    pub access: ServerAccess,
    pub calls: Calls,
    pub kept: KeptConnections,
}

impl App {
    pub async fn report_problem(
        &self,
        login: &Login,
        problem: LoginProblem,
        reason: Option<Reason>,
    ) {
        log_if_unsaved(self.store.report_problem(login, problem, reason).await);
    }

    pub async fn report_working_call(&self, login: &Login) {
        log_if_unsaved(self.store.report_working_call(login).await);
    }
}

fn log_if_unsaved(saved: anyhow::Result<()>) {
    if let Err(error) = saved {
        tracing::warn!("What is wrong with a login can't be saved: {error:#}");
    }
}

pub type Shared = State<Arc<App>>;

pub struct Problem(pub StatusCode, pub String);

#[derive(Serialize, ToSchema)]
pub struct Refusal {
    error: String,
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        (self.0, Json(Refusal { error: self.1 })).into_response()
    }
}

impl From<anyhow::Error> for Problem {
    fn from(error: anyhow::Error) -> Self {
        tracing::error!("A request from the dashboard failed: {error:#}");
        let sentence =
            "The proxy has a problem. Try again in a moment. If it stays, its log says why.";
        Self(StatusCode::SERVICE_UNAVAILABLE, sentence.to_owned())
    }
}

#[derive(FromRequest)]
#[from_request(via(Json), rejection(Problem))]
pub struct Body<T>(pub T);

impl From<JsonRejection> for Problem {
    fn from(rejection: JsonRejection) -> Self {
        let sentence = "The page sent something that can't be used. Reload it and try again.";
        Self(rejection.status(), sentence.to_owned())
    }
}

pub(crate) fn refused(reason: impl Into<String>) -> Problem {
    Problem(StatusCode::UNPROCESSABLE_ENTITY, reason.into())
}

type Routes = OpenApiRouter<Arc<App>>;

fn routes(protect: impl FnOnce(Routes) -> Routes) -> Routes {
    let behind_the_password = profiles::routes()
        .merge(tools::routes())
        .merge(logins::routes())
        .merge(sign_ins::routes())
        .merge(apps::routes())
        .merge(calls::routes());
    password::routes().merge(protect(behind_the_password))
}

pub fn router(app: Arc<App>) -> Router {
    let session = from_fn_with_state(app.clone(), password::require_session);
    let (router, _) = routes(|routes| routes.route_layer(session)).split_for_parts();
    router
        .fallback(async || Problem(StatusCode::NOT_FOUND, "There's nothing here.".to_owned()))
        .layer(from_fn_with_state(
            app.clone(),
            refuse_other_names_and_pages_and_caching,
        ))
        .with_state(app)
}

pub fn description() -> OpenApi {
    let mut description = routes(|routes| routes).into_openapi();
    description.info = Info::new(NAME, env!("CARGO_PKG_VERSION"));
    description
}

async fn refuse_other_names_and_pages_and_caching(
    State(app): Shared,
    request: Request,
    next: Next,
) -> Response {
    let reads = [Method::GET, Method::HEAD].contains(request.method());
    let origin = request.headers().get(ORIGIN);
    let mut response = if !asks_for(&request, &app.addresses.name) {
        let sentence = "Open the dashboard at its own address, such as http://localhost:8800. It only answers there.";
        Problem(StatusCode::FORBIDDEN, sentence.to_owned()).into_response()
    } else if reads || origin.is_some_and(|it| *it == *app.addresses.dashboard) {
        next.run(request).await
    } else {
        let sentence = "Only the dashboard's own pages can change something.";
        Problem(StatusCode::FORBIDDEN, sentence.to_owned()).into_response()
    };
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}
