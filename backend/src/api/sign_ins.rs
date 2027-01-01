use super::{
    App, Body, Problem, Refusal, Shared,
    logins::{self, Login, Tool},
    password::secret_of_the_session,
};
use crate::signin::{flow, oauth::Asked};
use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use url::form_urlencoded;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

#[derive(Deserialize, ToSchema)]
pub struct NewSignIn {
    url: String,
    name: String,
    note: String,
    profiles: Vec<String>,
    own_client: Option<OwnClient>,
    #[serde(default)]
    scopes: String,
    #[serde(default)]
    extra: String,
}

#[derive(Deserialize, ToSchema)]
pub struct OwnClient {
    pub id: String,
    #[schema(value_type = Option<String>)]
    pub secret: Option<SecretString>,
}

#[derive(Serialize, ToSchema)]
pub struct SignInPage {
    go: String,
}

#[derive(Deserialize, ToSchema)]
pub struct CameBack {
    query: String,
}

#[derive(Serialize, ToSchema)]
pub struct Finished {
    name: String,
    #[schema(required)]
    account: Option<String>,
    others: Vec<String>,
    #[schema(required)]
    tools: Option<Vec<Tool>>,
    keep: String,
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(start))
        .routes(routes!(finish))
        .routes(routes!(keep))
}

#[utoipa::path(post, path = "/api/sign-ins", request_body = NewSignIn, responses((status = OK, body = SignInPage), (status = "default", body = Refusal)))]
async fn start(
    State(app): Shared,
    headers: HeaderMap,
    Body(new): Body<NewSignIn>,
) -> Result<Json<SignInPage>, Problem> {
    let asked = Asked {
        scopes: new.scopes.split_whitespace().map(Into::into).collect(),
        more: Vec::new(),
        extra: form_urlencoded::parse(new.extra.trim().as_bytes())
            .into_owned()
            .collect(),
    };
    let login = logins::NewLogin {
        url: new.url,
        name: new.name,
        note: new.note,
        profiles: new.profiles,
        key: None,
        key_header: None,
    };
    let login = logins::described(&app, login)?;
    let logins = app.store.every_login().await?;
    if logins.iter().any(|other| other.label == login.label) {
        return Err(logins::name_taken());
    }
    let session = secret_of_the_session(&headers)?;
    let page = flow::start(&app, session, login, new.own_client, asked).await?;
    Ok(Json(SignInPage { go: page.into() }))
}

#[utoipa::path(post, path = "/api/sign-ins/finish", request_body = CameBack, responses((status = OK, body = Finished), (status = "default", body = Refusal)))]
async fn finish(
    State(app): Shared,
    headers: HeaderMap,
    Body(CameBack { query }): Body<CameBack>,
) -> Result<Json<Finished>, Problem> {
    let (finished, keep) = flow::finish(&app, secret_of_the_session(&headers)?, &query).await?;
    let account = finished.sign_in.account.as_ref();
    Ok(Json(Finished {
        name: finished.new.label.clone(),
        account: account.map(|account| account.shown.clone()),
        others: finished.may_be_the_same.clone(),
        tools: finished.tools.as_deref().map(logins::shown).transpose()?,
        keep,
    }))
}

#[utoipa::path(post, path = "/api/sign-ins/{id}/keep", params(("id" = String, Path)), responses((status = CREATED, body = Login), (status = "default", body = Refusal)))]
async fn keep(
    State(app): Shared,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<Login>), Problem> {
    let login = flow::keep(&app, secret_of_the_session(&headers)?, &id).await?;
    let login = logins::shown_login(&app, login).await?;
    Ok((StatusCode::CREATED, Json(login)))
}
