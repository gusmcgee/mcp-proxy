use super::{App, Problem, Refusal, Shared};
use crate::{store::Effect, tools};
use axum::{Json, extract::State};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Serialize, ToSchema)]
pub struct Login {
    pub id: i64,
    pub name: String,
    pub server: String,
    pub tools: Vec<Tool>,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub effect: Effect,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new().routes(routes!(logins))
}

#[utoipa::path(get, path = "/api/logins", responses((status = OK, body = Vec<Login>), (status = "default", body = Refusal)))]
async fn logins(State(app): Shared) -> Result<Json<Vec<Login>>, Problem> {
    tools::refresh_old_lists(&app).await?;
    Ok(Json(app.store.all_logins().await?))
}
