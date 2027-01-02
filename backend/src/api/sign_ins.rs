use super::{
    App, Body, Problem, Refusal, Shared,
    logins::{self, Login, Tool},
    password::secret_of_the_session,
    refused,
};
use crate::{
    signin::{
        flow::{self, Goal, OwnClient},
        oauth::{Account, Asked},
    },
    store::Credential,
};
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
    own_client: Option<ClientId>,
    #[serde(default)]
    scopes: String,
    #[serde(default)]
    extra: String,
}

#[derive(Deserialize, ToSchema)]
pub struct SignInAgain {
    own_client: Option<ClientId>,
    scopes: Option<String>,
    extra: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(untagged)]
pub enum ClientId {
    OfLogin {
        from_login: i64,
    },
    Typed {
        id: String,
        #[schema(value_type = Option<String>)]
        secret: Option<SecretString>,
    },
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
    is_new: bool,
    #[schema(required)]
    account: Option<String>,
    #[schema(required)]
    before: Option<String>,
    others: Vec<String>,
    #[schema(required)]
    tools: Option<Vec<Tool>>,
    profiles: Vec<String>,
    #[schema(required)]
    keep: Option<String>,
}

impl From<ClientId> for OwnClient {
    fn from(client: ClientId) -> Self {
        match client {
            ClientId::OfLogin { from_login } => Self::OfLogin(from_login),
            ClientId::Typed { id, secret } => Self::Typed { id, secret },
        }
    }
}

pub fn routes() -> OpenApiRouter<Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(start))
        .routes(routes!(start_again))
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
        scopes: each(&new.scopes),
        extra: pairs(&new.extra),
        ..Asked::default()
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
    let goal = Goal::New(login);
    go(&app, &headers, goal, new.own_client, asked).await
}

#[utoipa::path(post, path = "/api/logins/{id}/sign-in", params(("id" = i64, Path)), request_body = SignInAgain, responses((status = OK, body = SignInPage), (status = "default", body = Refusal)))]
async fn start_again(
    State(app): Shared,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Body(again): Body<SignInAgain>,
) -> Result<Json<SignInPage>, Problem> {
    let login = app.store.saved_login(id).await?.ok_or_else(logins::gone)?;
    let mut asked = match &login.credential {
        Credential::SignIn(sign_in) => sign_in.asked.clone(),
        Credential::Open => Asked::default(),
        Credential::Key { .. } => {
            return Err(refused("This login has a key, so change that instead."));
        }
    };
    if let Some(scopes) = again.scopes {
        asked = Asked {
            scopes: each(&scopes),
            extra: asked.extra,
            ..Asked::default()
        };
    }
    if let Some(extra) = again.extra {
        asked.extra = pairs(&extra);
    }
    go(&app, &headers, Goal::Again(login), again.own_client, asked).await
}

fn each(scopes: &str) -> Vec<String> {
    scopes.split_whitespace().map(Into::into).collect()
}

fn pairs(extra: &str) -> Vec<(String, String)> {
    let pairs = form_urlencoded::parse(extra.trim().as_bytes());
    pairs.into_owned().collect()
}

async fn go(
    app: &App,
    headers: &HeaderMap,
    goal: Goal,
    own: Option<ClientId>,
    asked: Asked,
) -> Result<Json<SignInPage>, Problem> {
    let session = secret_of_the_session(headers)?;
    let page = flow::start(app, session, goal, own.map(Into::into), asked).await?;
    Ok(Json(SignInPage { go: page.into() }))
}

#[utoipa::path(post, path = "/api/sign-ins/finish", request_body = CameBack, responses((status = OK, body = Finished), (status = "default", body = Refusal)))]
async fn finish(
    State(app): Shared,
    headers: HeaderMap,
    Body(CameBack { query }): Body<CameBack>,
) -> Result<Json<Finished>, Problem> {
    let (finished, keep) = flow::finish(&app, secret_of_the_session(&headers)?, &query).await?;
    let shown = |account: &Option<Account>| account.as_ref().map(|account| account.shown.clone());
    Ok(Json(Finished {
        name: finished.goal.name().to_owned(),
        is_new: matches!(finished.goal, Goal::New(_)),
        account: shown(&finished.sign_in.account),
        before: shown(&finished.before),
        others: finished.may_be_the_same.clone(),
        tools: (finished.tools.as_ref())
            .map(|(tools, _)| logins::shown(tools))
            .transpose()?,
        profiles: finished.goal.profiles().to_vec(),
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
