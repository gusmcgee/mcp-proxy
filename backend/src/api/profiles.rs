//! Profiles and their servers, as the dashboard shows and changes them.

use super::{
    App, Body, Problem, Refusal, Shared,
    apps::{self, ConnectedApp},
};
use crate::{
    check::{Usable, usable},
    store::{self, Store},
};
use axum::{Json, extract::State, http::StatusCode};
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
    /// Only up to the port. The rest can hold a key.
    url: String,
}

#[derive(Deserialize, ToSchema)]
pub struct NewProfile {
    name: String,
}

#[derive(Deserialize, ToSchema)]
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
async fn profiles(State(app): Shared) -> Result<Json<Vec<Profile>>, Problem> {
    let mut shown = Vec::new();
    for profile in app.store.profiles().await? {
        shown.push(show(&app, profile).await?);
    }
    Ok(Json(shown))
}

#[utoipa::path(post, path = "/api/profiles", request_body = NewProfile, responses((status = CREATED, body = Profile), (status = "default", body = Refusal)))]
async fn make_profile(
    State(app): Shared,
    Body(new): Body<NewProfile>,
) -> Result<(StatusCode, Json<Profile>), Problem> {
    let name = new.name.trim();
    if !(1..=60).contains(&name.chars().count()) || name.contains(char::is_control) {
        return Err(refused("A profile's name needs 1 to 60 characters."));
    }
    let Some(profile) = app.store.make_profile(name).await? else {
        return Err(refused("There's already a profile with this name."));
    };
    Ok((StatusCode::CREATED, Json(show(&app, profile).await?)))
}

/// Add a server to a profile, if it can be used.
#[utoipa::path(post, path = "/api/servers", request_body = NewServer, responses((status = CREATED), (status = "default", body = Refusal)))]
async fn add_server(State(app): Shared, Body(new): Body<NewServer>) -> Result<StatusCode, Problem> {
    if !Store::is_label(&new.name) {
        return Err(refused(
            "A server's name can have up to 16 lowercase letters, digits, - and _, but not two _ in a row.",
        ));
    }
    if app.store.profile(&new.profile).await?.is_none() {
        return Err(refused("This profile is gone. Reload the page."));
    }
    let Usable { url, tools } = usable(&app.client, &new.url).await.map_err(refused)?;
    let added = app.store.add_server(&new.profile, &new.name, url.as_str());
    let Some(login) = added.await? else {
        return Err(refused("There's already a server with this name."));
    };
    // The server is added even if this fails, and then the first call reads its tools.
    if let Err(error) = app.store.save_tools(login, &tools).await {
        tracing::warn!("The tools of {:?} can't be saved: {error:#}", new.name);
    }
    Ok(StatusCode::CREATED)
}

async fn show(app: &App, profile: store::Profile) -> anyhow::Result<Profile> {
    let servers = profile.servers.into_iter();
    Ok(Profile {
        url: app.addresses.profile(&profile.id),
        servers: servers.map(|(name, url)| Server { name, url }).collect(),
        apps: apps::of_profile(app, &profile.id).await?,
        id: profile.id,
        name: profile.name,
    })
}

fn refused(reason: impl Into<String>) -> Problem {
    Problem(StatusCode::UNPROCESSABLE_ENTITY, reason.into())
}
