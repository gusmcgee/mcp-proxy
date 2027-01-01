use super::{App, Body, Problem, Refusal, Shared, apps::ConnectedApp, refused};
use crate::{
    check::{Usable, usable},
    store::{self, LoginInProfile, NotMade, Store},
};
use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Serialize, ToSchema)]
pub struct Profile {
    id: String,
    name: String,
    url: String,
    servers: Vec<Server>,
    logins: Vec<LoginInProfile>,
    apps: Vec<ConnectedApp>,
}

#[derive(Serialize, ToSchema)]
pub struct Server {
    name: String,
    url: String,
}

#[derive(Deserialize, ToSchema)]
pub struct NewProfile {
    name: String,
    #[serde(default)]
    logins: Vec<i64>,
}

#[derive(Deserialize, ToSchema)]
pub struct LoginsOfProfile {
    logins: Vec<i64>,
}

#[derive(Deserialize, ToSchema)]
pub struct NewServer {
    url: String,
    name: String,
    profile: String,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(profiles, make_profile))
        .routes(routes!(set_logins))
        .routes(routes!(add_server))
}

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
    let made = app.store.make_profile(name, &new.logins).await?;
    let profile = made.map_err(|problem| {
        refused(match problem {
            NotMade::NameTaken => "There's already a profile with this name.",
            NotMade::LoginGone => "One of these logins is gone. Reload the page.",
        })
    })?;
    Ok((StatusCode::CREATED, Json(show(&app, profile).await?)))
}

#[utoipa::path(put, path = "/api/profiles/{id}/logins", params(("id" = String, Path)), request_body = LoginsOfProfile, responses((status = OK, body = Profile), (status = "default", body = Refusal)))]
async fn set_logins(
    State(app): Shared,
    Path(id): Path<String>,
    Body(wanted): Body<LoginsOfProfile>,
) -> Result<Json<Profile>, Problem> {
    let gone = || refused("This profile or one of these logins is gone. Reload the page.");
    if !app.store.set_logins(&id, &wanted.logins).await? {
        return Err(gone());
    }
    let profile = app.store.profile(&id).await?.ok_or_else(gone)?;
    Ok(Json(show(&app, profile).await?))
}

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
    if let Err(error) = app.store.save_tools(login, &tools).await {
        tracing::warn!(
            "Added {:?}, but its tools can't be saved, so the first call reads them: {error:#}",
            new.name
        );
    }
    Ok(StatusCode::CREATED)
}

async fn show(app: &App, profile: store::Profile) -> anyhow::Result<Profile> {
    let servers = profile.servers.into_iter();
    Ok(Profile {
        url: app.addresses.profile(&profile.id),
        servers: servers.map(|(name, url)| Server { name, url }).collect(),
        logins: profile.logins,
        apps: app.store.connected(&profile.id).await?,
        id: profile.id,
        name: profile.name,
    })
}
