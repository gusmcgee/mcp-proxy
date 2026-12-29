//! The apps that may use a profile, and the approval of a new one.

use super::{App, Body, Problem, Refusal, Shared};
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
    // Of its access. The same app can have several, such as on two computers.
    id: String,
    /// The app chose it.
    name: String,
    #[serde(with = "rfc3339")]
    connected_at: OffsetDateTime,
    #[serde(with = "rfc3339::option")]
    #[schema(required)]
    last_used_at: Option<OffsetDateTime>,
}

/// What an app asks for.
#[derive(Serialize, ToSchema)]
pub struct Approval {
    /// The name that the app chose.
    pub app: String,
    /// The profile's name.
    pub profile: String,
    /// The names of its servers.
    pub servers: Vec<String>,
    /// Where the browser goes afterwards.
    pub returns_to: String,
}

#[derive(Deserialize, ToSchema)]
pub struct Answer {
    /// What the app opened the page with, unchanged.
    query: String,
    approve: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Next {
    /// The address where the browser goes next.
    go: String,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(remove_app))
        .routes(routes!(approval, answer))
}

/// The apps that signed in to this profile.
pub async fn of_profile(app: &App, profile: &str) -> anyhow::Result<Vec<ConnectedApp>> {
    app.access.apps(profile).await
}

/// End an app's access. It's no problem if that's already gone.
#[utoipa::path(delete, path = "/api/apps/{id}", params(("id" = String, Path)), responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn remove_app(State(app): Shared, Path(id): Path<String>) -> Result<StatusCode, Problem> {
    app.access.remove(&id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What the app asks for that opened the page. The request has the page's whole query, unchanged.
#[utoipa::path(get, path = "/api/approval", responses((status = OK, body = Approval), (status = "default", body = Refusal)))]
async fn approval(
    State(app): Shared,
    RawQuery(query): RawQuery,
) -> Result<Json<Approval>, Problem> {
    Ok(Json(app.access.asked(&query.unwrap_or_default()).await?))
}

#[utoipa::path(post, path = "/api/approval", request_body = Answer, responses((status = OK, body = Next), (status = "default", body = Refusal)))]
async fn answer(State(app): Shared, Body(answer): Body<Answer>) -> Result<Json<Next>, Problem> {
    let go = app.access.answer(&answer.query, answer.approve).await?;
    Ok(Json(Next { go }))
}
