//! The dashboard's password, and who is signed in with it.

use super::{App, Body, Problem, Refusal, Shared};
use crate::store::Store;
use axum::{
    Json,
    extract::Request,
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

pub struct Password;

impl Password {
    pub async fn start(_: &Store) -> anyhow::Result<Self> {
        Ok(Self)
    }
}

#[derive(Serialize, ToSchema)]
pub struct State {
    #[schema(inline)]
    state: Stage,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[expect(dead_code, reason = "nobody can sign in yet")]
enum Stage {
    /// There's no password yet.
    FirstVisit,
    SignedOut,
    SignedIn,
}

#[derive(Deserialize, ToSchema)]
#[expect(dead_code, reason = "nobody can set a password yet")]
pub struct NewPassword {
    /// The one from the log.
    #[schema(value_type = String)]
    code: SecretString,
    #[schema(value_type = String)]
    password: SecretString,
}

#[derive(Deserialize, ToSchema)]
#[expect(dead_code, reason = "nobody can sign in yet")]
pub struct SignIn {
    #[schema(value_type = String)]
    password: SecretString,
}

pub fn routes() -> OpenApiRouter<std::sync::Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(state))
        .routes(routes!(set_password))
        .routes(routes!(sign_in, sign_out))
}

/// Lets a request through if it's from someone who is signed in.
pub async fn signed_in(
    axum::extract::State(app): Shared,
    request: Request,
    next: Next,
) -> Response {
    match check(&app, request.headers()).await {
        Ok(()) => next.run(request).await,
        Err(problem) => problem.into_response(),
    }
}

/// The one check for everything that needs the password.
async fn check(_: &App, _: &HeaderMap) -> Result<(), Problem> {
    Err(Problem(
        StatusCode::UNAUTHORIZED,
        "Sign in first.".to_owned(),
    ))
}

/// Which page to show.
#[utoipa::path(get, path = "/api/state", responses((status = OK, body = State), (status = "default", body = Refusal)))]
async fn state() -> Result<Json<State>, Problem> {
    Err(Problem::not_built())
}

/// Set the first password.
#[utoipa::path(post, path = "/api/password", request_body = NewPassword, responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn set_password(Body(_): Body<NewPassword>) -> Result<StatusCode, Problem> {
    Err(Problem::not_built())
}

#[utoipa::path(post, path = "/api/session", request_body = SignIn, responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn sign_in(Body(_): Body<SignIn>) -> Result<StatusCode, Problem> {
    Err(Problem::not_built())
}

#[utoipa::path(delete, path = "/api/session", responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn sign_out(
    axum::extract::State(app): Shared,
    headers: HeaderMap,
) -> Result<StatusCode, Problem> {
    check(&app, &headers).await?;
    Err(Problem::not_built())
}

/// Deletes what has expired.
pub async fn tidy(_: &App) -> anyhow::Result<()> {
    Ok(())
}
