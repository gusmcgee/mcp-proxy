use super::{App, Body, Problem, Refusal, Shared};
use crate::{
    access::{self, Decision},
    store::LoginProblem,
};
use axum::{
    Json,
    extract::{Path, RawQuery, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use time::{OffsetDateTime, serde::rfc3339};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ConnectedApp {
    id: String,
    pub name: String,
    #[serde(with = "rfc3339")]
    connected_at: OffsetDateTime,
    #[serde(with = "rfc3339::option")]
    #[schema(required)]
    last_used_at: Option<OffsetDateTime>,
}

#[derive(Serialize, ToSchema)]
pub struct Approval {
    pub says: String,
    pub name: String,
    pub profile: String,
    pub returns_to: String,
    pub logins: Vec<ProfileLogin>,
    pub can_change: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct ProfileLogin {
    pub name: String,
    #[schema(required)]
    pub account: Option<String>,
    #[schema(required)]
    pub problem: Option<LoginProblem>,
}

#[derive(Deserialize, ToSchema)]
pub struct Answer {
    query: String,
    approve: bool,
    #[serde(default)]
    name: String,
}

#[derive(Serialize, ToSchema)]
pub struct Next {
    go: String,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(remove_app))
        .routes(routes!(approval, answer))
}

#[utoipa::path(delete, path = "/api/apps/{id}", params(("id" = String, Path)), responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn remove_app(State(app): Shared, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    if let Ok(id) = id.parse() {
        app.store.remove_access(id).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/api/approval", responses((status = OK, body = Approval), (status = "default", body = Refusal)))]
async fn approval(
    State(app): Shared,
    RawQuery(query): RawQuery,
) -> Result<Json<Approval>, Problem> {
    Ok(Json(access::asked(&app, &query.unwrap_or_default()).await?))
}

#[utoipa::path(post, path = "/api/approval", request_body = Answer, responses((status = OK, body = Next), (status = "default", body = Refusal)))]
async fn answer(State(app): Shared, Body(answer): Body<Answer>) -> Result<Json<Next>, Problem> {
    let decision = if answer.approve {
        Decision::ApproveAs(&answer.name)
    } else {
        Decision::Decline
    };
    let go = access::answer(&app, &answer.query, decision).await?;
    Ok(Json(Next { go }))
}
