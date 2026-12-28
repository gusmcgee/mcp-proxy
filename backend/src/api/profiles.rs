//! Profiles and their servers, as the dashboard shows and changes them.

use super::{App, Body, Problem, Refusal, apps::ConnectedApp};
use axum::{Json, http::StatusCode};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Serialize, ToSchema)]
pub struct Profile {
    id: String,
    name: String,
    /// What an app needs to use it.
    url: String,
    servers: Vec<Server>,
    apps: Vec<ConnectedApp>,
}

#[derive(Serialize, ToSchema)]
pub struct Server {
    name: String,
    url: String,
}

#[derive(Deserialize, ToSchema)]
#[expect(dead_code, reason = "no profile can be made yet")]
pub struct NewProfile {
    name: String,
}

#[derive(Deserialize, ToSchema)]
#[expect(dead_code, reason = "no server can be added yet")]
pub struct NewServer {
    url: String,
    name: String,
    /// The profile's ID.
    profile: String,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(profiles, make_profile))
        .routes(routes!(add_server))
}

/// All profiles. It doesn't contact any server.
#[utoipa::path(get, path = "/api/profiles", responses((status = OK, body = Vec<Profile>), (status = "default", body = Refusal)))]
async fn profiles() -> Result<Json<Vec<Profile>>, Problem> {
    Err(Problem::not_built())
}

#[utoipa::path(post, path = "/api/profiles", request_body = NewProfile, responses((status = CREATED, body = Profile), (status = "default", body = Refusal)))]
async fn make_profile(Body(_): Body<NewProfile>) -> Result<(StatusCode, Json<Profile>), Problem> {
    Err(Problem::not_built())
}

/// Add a server to a profile, if it can be used.
#[utoipa::path(post, path = "/api/servers", request_body = NewServer, responses((status = CREATED), (status = "default", body = Refusal)))]
async fn add_server(Body(_): Body<NewServer>) -> Result<StatusCode, Problem> {
    Err(Problem::not_built())
}
