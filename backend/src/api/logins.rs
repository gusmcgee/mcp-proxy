use super::{App, Body, Problem, Refusal, Shared, refused};
use crate::{
    check,
    signin::{
        flow,
        oauth::{Wrong, discover},
    },
    store::{Credential, Effect, LoginProblem, NewLogin as Saved, NotAdded, Reason, Store},
    tools,
    upstream::{self, Failure, Speaks},
};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderName, HeaderValue, StatusCode},
};
use rmcp::model;
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use time::{OffsetDateTime, serde::rfc3339};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Serialize, ToSchema)]
pub struct Login {
    pub id: i64,
    pub name: String,
    pub server: String,
    pub kind: Kind,
    #[schema(required)]
    pub account: Option<String>,
    pub own_client: bool,
    pub permissions: Vec<String>,
    pub note: String,
    #[schema(required)]
    pub problem: Option<LoginProblem>,
    #[schema(required)]
    pub reason: Option<Reason>,
    #[schema(required)]
    #[serde(with = "rfc3339::option")]
    pub tools_from: Option<OffsetDateTime>,
    pub tools: Vec<Tool>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Open,
    Key,
    SignIn,
    Address,
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub effect: Effect,
}

#[derive(Deserialize, ToSchema)]
pub struct Address {
    url: String,
}

#[derive(Serialize, ToSchema)]
pub struct Checked {
    url: String,
    needs: Needs,
    #[schema(required)]
    why_no_page: Option<String>,
    callback: String,
    #[schema(required)]
    help: Option<String>,
    reusable: Vec<Reusable>,
    #[schema(required)]
    tools: Option<Vec<Tool>>,
}

#[derive(Serialize, ToSchema)]
pub struct Reusable {
    login: i64,
    name: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Needs {
    Nothing,
    Key,
    Browser,
    OwnClient,
}

#[derive(Deserialize, ToSchema)]
pub struct NewLogin {
    pub(super) url: String,
    pub(super) name: String,
    pub(super) note: String,
    pub(super) profiles: Vec<String>,
    #[schema(value_type = Option<String>)]
    pub(super) key: Option<SecretString>,
    pub(super) key_header: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct ChangedLogin {
    note: Option<String>,
    url: Option<String>,
    #[schema(value_type = Option<String>)]
    key: Option<SecretString>,
    key_header: Option<String>,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(logins, add_login))
        .routes(routes!(check_server))
        .routes(routes!(change_login, delete_login))
}

#[utoipa::path(get, path = "/api/logins", responses((status = OK, body = Vec<Login>), (status = "default", body = Refusal)))]
async fn logins(State(app): Shared) -> Result<Json<Vec<Login>>, Problem> {
    tools::refresh_old_lists(&app).await?;
    Ok(Json(app.store.shown_logins(None).await?))
}

#[utoipa::path(post, path = "/api/logins/check", request_body = Address, responses((status = OK, body = Checked), (status = "default", body = Refusal)))]
async fn check_server(
    State(app): Shared,
    Body(asked): Body<Address>,
) -> Result<Json<Checked>, Problem> {
    let url = check::address(&app.addresses, &asked.url).map_err(refused)?;
    let (page, tools) = tokio::join!(
        discover(&app.clients, &url),
        upstream::tools(&app.clients, &url, &Credential::Open, None)
    );
    let (needs, why_no_page) = match (&page, &tools) {
        (Ok(Some(page)), _) if page.register.is_some() => (Needs::Browser, None),
        (Ok(Some(_)), _) => (Needs::OwnClient, None),
        (_, Ok(_)) => (Needs::Nothing, None),
        (
            _,
            Err(
                Failure::SignIn
                | Failure::Forbidden
                | Failure::NeedsMoreAccess { .. }
                | Failure::Refused,
            ),
        ) => match &page {
            Err(Wrong::NoAnswer) => return Err(refused(flow::explain(&Wrong::NoAnswer))),
            Err(wrong) => (Needs::Key, Some(flow::explain(wrong).to_owned())),
            Ok(_) => (Needs::Key, None),
        },
        (_, Err(failure)) => {
            let why = check::why_not(&app.clients, &url, &Credential::Open, failure);
            return Err(refused(why));
        }
    };
    let page = page.ok().flatten();
    let mut reusable = Vec::new();
    if let Some(page) = &page {
        let shown = app.store.shown_logins(None).await?;
        let works = |id| {
            shown
                .iter()
                .any(|login| login.id == id && login.problem.is_none())
        };
        for login in app.store.every_login().await? {
            if (login.own_client()).is_some_and(|client| client.issuer == page.issuer) {
                reusable.push(Reusable {
                    login: login.id,
                    name: login.label,
                });
            }
        }
        reusable.sort_by_key(|login| !works(login.login));
    }
    Ok(Json(Checked {
        url: url.into(),
        needs,
        why_no_page,
        callback: flow::return_address(&app),
        help: page.and_then(|page| page.help).map(Into::into),
        reusable,
        tools: tools.ok().map(|(tools, _)| shown(&tools)).transpose()?,
    }))
}

pub(super) fn shown(tools: &[model::Tool]) -> anyhow::Result<Vec<Tool>> {
    let listed = Store::listed(tools)?.into_iter();
    let shown = listed.map(|(name, tool)| Tool {
        name: name.to_owned(),
        description: tool.description().to_owned(),
        effect: tool.effect,
    });
    Ok(shown.collect())
}

#[utoipa::path(post, path = "/api/logins", request_body = NewLogin, responses((status = CREATED, body = Login), (status = "default", body = Refusal)))]
async fn add_login(
    State(app): Shared,
    Body(new): Body<NewLogin>,
) -> Result<(StatusCode, Json<Login>), Problem> {
    let new = described(&app, new)?;
    let tools = check::tools(&app.clients, &new.url, &new.credential, None).await;
    let id = save_new(&app, &new, Some(&tools.map_err(refused)?)).await?;
    Ok((StatusCode::CREATED, Json(shown_login(&app, id).await?)))
}

pub(super) fn described(app: &App, new: NewLogin) -> Result<Saved, Problem> {
    if !Store::is_label(&new.name) {
        return Err(refused(
            "A login's name can have up to 16 lowercase letters, digits, - and _, but not two _ in a row.",
        ));
    }
    Ok(Saved {
        credential: credential(new.key, new.key_header)?,
        note: note(&new.note)?,
        url: check::address(&app.addresses, &new.url).map_err(refused)?,
        label: new.name,
        profiles: new.profiles,
    })
}

pub(crate) async fn save_new(
    app: &App,
    new: &Saved,
    found: Option<&(Vec<model::Tool>, Speaks)>,
) -> Result<i64, Problem> {
    let id = app.store.add_login(new).await?.map_err(|why| match why {
        NotAdded::NameTaken => name_taken(),
        NotAdded::ProfileGone => refused("This profile is gone. Reload the page."),
    })?;
    if let Some(found) = found {
        save_tools(app, id, 0, found).await;
    }
    Ok(id)
}

pub(super) fn name_taken() -> Problem {
    refused("There's already a login with this name.")
}

#[utoipa::path(patch, path = "/api/logins/{id}", params(("id" = i64, Path)), request_body = ChangedLogin, responses((status = OK, body = Login), (status = "default", body = Refusal)))]
async fn change_login(
    State(app): Shared,
    Path(id): Path<i64>,
    Body(change): Body<ChangedLogin>,
) -> Result<Json<Login>, Problem> {
    let note = change.note.as_deref().map(note).transpose()?;
    let login = app.store.saved_login(id).await?.ok_or_else(gone)?;
    let url = change.url.map(|url| check::address(&app.addresses, &url));
    let url = url.transpose().map_err(refused)?;
    if (url.as_ref()).is_some_and(|url| url.origin() != login.url.origin()) {
        return Err(refused(
            "A login stays on its server. Add a new one for another server.",
        ));
    }
    let header = change.key_header.as_deref().map(header_for_a_key);
    let header = header.transpose()?;
    if header.is_some() && change.key.is_none() {
        return Err(refused("Enter the key."));
    }
    let key = change.key.map(usable_key).transpose()?;
    let mut tools = None;
    if url.is_some() || key.is_some() {
        let credential = match (key.clone(), login.credential.clone()) {
            (Some(key), Credential::Key { header: before, .. }) => Credential::Key {
                header: header.clone().or(before),
                key,
            },
            (Some(key), Credential::Open) => Credential::Key {
                header: header.clone(),
                key,
            },
            (_, Credential::SignIn(_)) => {
                return Err(refused(
                    "You signed in to this login on the server's page, so it has no key and keeps its address.",
                ));
            }
            (None, as_before) => as_before,
        };
        let url = url.as_ref().unwrap_or(&login.url);
        let found = check::tools(&app.clients, url, &credential, login.speaks).await;
        tools = Some(found.map_err(refused)?);
    }
    let changed = app.store.change_login(
        &login,
        note.as_deref(),
        url.as_ref(),
        key.as_ref(),
        header.as_ref(),
    );
    let access_version = changed
        .await?
        .ok_or_else(|| refused("This login was changed or deleted meanwhile. Reload the page."))?;
    if let Some(tools) = tools {
        save_tools(&app, id, access_version, &tools).await;
    }
    Ok(Json(shown_login(&app, id).await?))
}

#[utoipa::path(delete, path = "/api/logins/{id}", params(("id" = i64, Path)), responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn delete_login(State(app): Shared, Path(id): Path<i64>) -> Result<StatusCode, Problem> {
    if app.store.delete_login(id).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(gone())
    }
}

pub(crate) async fn save_tools(
    app: &App,
    login: i64,
    access_version: i32,
    (tools, speaks): &(Vec<model::Tool>, Speaks),
) {
    let saved = app.store.save_tools(login, access_version, tools, *speaks);
    if let Err(error) = saved.await {
        tracing::warn!(
            "The tools of a login can't be saved, so the first call reads them: {error:#}"
        );
    }
}

pub(super) async fn shown_login(app: &App, id: i64) -> Result<Login, Problem> {
    let mut found = app.store.shown_logins(Some(id)).await?;
    found.pop().ok_or_else(gone)
}

pub(crate) fn gone() -> Problem {
    refused("This login is gone. Reload the page.")
}

fn note(text: &str) -> Result<String, Problem> {
    let text = text.trim();
    if text.chars().count() > 200 || text.contains(char::is_control) {
        return Err(refused(
            "A note can have up to 200 characters, all on one line.",
        ));
    }
    Ok(text.to_owned())
}

fn credential(key: Option<SecretString>, header: Option<String>) -> Result<Credential, Problem> {
    if key.is_none() && header.is_none() {
        return Ok(Credential::Open);
    }
    Ok(Credential::Key {
        key: usable_key(key.unwrap_or_default())?,
        header: header.as_deref().map(header_for_a_key).transpose()?,
    })
}

fn usable_key(key: SecretString) -> Result<SecretString, Problem> {
    let key = key.expose_secret().trim();
    if key.is_empty() {
        return Err(refused("Enter the key."));
    }
    if HeaderValue::from_str(key).is_err() {
        return Err(refused(
            "This key can't be sent, because it has a line break or a special character in it. Copy it again.",
        ));
    }
    Ok(key.into())
}

fn header_for_a_key(name: &str) -> Result<HeaderName, Problem> {
    const TAKEN: &str = "accept connection content-length content-type cookie expect host keep-alive last-event-id \
                         origin te trailer transfer-encoding upgrade";
    let header = HeaderName::try_from(name.trim()).ok().filter(|header| {
        let name = header.as_str();
        TAKEN.split(' ').all(|taken| name != taken)
            && !name.starts_with("mcp-")
            && !name.starts_with("proxy-")
    });
    header.ok_or_else(|| {
        refused("This header can't hold a key. Use the name that the server's instructions give.")
    })
}
