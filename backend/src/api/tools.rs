use super::{App, Body, Problem, Refusal, Shared, refused};
use axum::{
    extract::{Path, State},
    http::StatusCode,
};
use serde::Deserialize;
use std::sync::Arc;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Deserialize, ToSchema)]
pub struct Switches {
    on: Vec<String>,
    off: Vec<String>,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new().routes(routes!(switch_tools))
}

#[utoipa::path(put, path = "/api/profiles/{id}/logins/{login}/tools", params(("id" = String, Path), ("login" = i64, Path)), request_body = Switches, responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn switch_tools(
    State(app): Shared,
    Path((profile, login)): Path<(String, String)>,
    Body(Switches { on, off }): Body<Switches>,
) -> Result<StatusCode, Problem> {
    let switched = match login.parse() {
        Ok(login) => app.store.switch(&profile, login, &on, &off).await?,
        Err(_) => false,
    };
    if !switched {
        return Err(refused(
            "This profile, its login or one of these tools is gone. Reload the page.",
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}
