mod access;
mod account;
mod challenge;
mod finding;

pub use access::{Answer, Asked, NewAccess, Once, SignIn, Tokens, exchange, renew};
pub use account::Account;
pub use finding::discover;

use crate::upstream::{Clients, NAME};
use axum::http::{
    StatusCode,
    header::{ACCEPT, CONTENT_TYPE},
};
use reqwest::{RequestBuilder, Response};
use secrecy::SecretString;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{net::SocketAddr, time::Duration};
use tokio::time::timeout;
use url::Url;

const LONGEST_WAIT: Duration = Duration::from_secs(10);
const LONGEST_WAIT_AFTER_USING_UP_A_TOKEN: Duration = Duration::from_secs(20);
const MOST_BYTES: usize = 1024 * 1024;
const JSON: &str = "application/json";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct AuthServer {
    pub issuer: String,
    pub authorize: Url,
    pub token: Url,
    pub register: Option<Url>,
    pub userinfo: Option<Url>,
    pub resource: String,
    pub scopes: Vec<String>,
    pub also: Vec<String>,
    pub help: Option<Url>,
    pub sends_issuer: bool,
    pub prompts: Vec<String>,
    pub needs_secret: bool,
    pub secret_in: SecretIn,
    #[serde(default)]
    pub answered_at_home: bool,
    #[serde(default)]
    pub only_pairwise: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub enum SecretIn {
    Header,
    Form,
    Either,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Client {
    pub issuer: String,
    pub id: String,
    #[serde(serialize_with = "access::exposed_if_any")]
    pub secret: Option<SecretString>,
    pub registered: bool,
    #[serde(default)]
    pub secret_in: Option<SecretIn>,
}

impl Client {
    pub fn is_same(&self, other: &Self) -> bool {
        self.issuer == other.issuer && self.id == other.id && self.registered == other.registered
    }
}

#[derive(Debug, PartialEq)]
pub enum Wrong {
    NoAnswer,
    Ended,
    ClientId,
    Declined,
    Permissions,
    Forged,
    Unusable(&'static str),
}

const CANT_REGISTER: Wrong = Wrong::Unusable(
    "This server didn't let the proxy register itself. Sign in with a client ID of your own.",
);

pub async fn register(
    clients: &Clients,
    server: &Url,
    at: &AuthServer,
    asked: &Asked,
    back: &Url,
) -> Result<Client, Wrong> {
    let address = at.register.as_ref().ok_or(CANT_REGISTER)?;
    let on_this_computer = matches!(back.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    let way_in = match at.secret_in {
        _ if !at.needs_secret => "none",
        SecretIn::Header => "client_secret_basic",
        SecretIn::Form | SecretIn::Either => "client_secret_post",
    };
    let mut about_us = json!({
        "client_name": NAME,
        "redirect_uris": [back.as_str()],
        "application_type": if on_this_computer { "native" } else { "web" },
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": way_in,
    });
    let scopes = asked.scopes_at(at).join(" ");
    let client = allowed(clients, server, at.answered_at_home, address).await?;
    let send = async |about_us: &Value| {
        let request = client.post(address.clone()).header(CONTENT_TYPE, JSON);
        ask(request.body(about_us.to_string())).await
    };
    let without_scopes = about_us.clone();
    if !scopes.is_empty() {
        about_us["scope"] = scopes.into();
    }
    let mut said = send(&about_us).await?;
    if said.status.is_client_error() && about_us != without_scopes {
        // Keycloak refuses to register scopes that its own sign-in page then gives.
        said = send(&without_scopes).await?;
    }
    let Said {
        status,
        page: answer,
        ..
    } = said;
    match text(&answer, "client_id") {
        Some(id) if status.is_success() => Ok(Client {
            issuer: at.issuer.clone(),
            id: id.to_owned(),
            secret: text(&answer, "client_secret")
                .filter(|_| answer["token_endpoint_auth_method"] != "none")
                .map(Into::into),
            registered: true,
            secret_in: match text(&answer, "token_endpoint_auth_method") {
                Some("client_secret_basic") => Some(SecretIn::Header),
                Some("client_secret_post") => Some(SecretIn::Form),
                _ => None,
            },
        }),
        _ => Err(CANT_REGISTER),
    }
}

async fn allowed<'a>(
    clients: &'a Clients,
    server: &Url,
    answered_at_home: bool,
    address: &Url,
) -> Result<&'a reqwest::Client, Wrong> {
    let client = clients.for_sign_in(server, answered_at_home, address).await;
    client.map_err(|_| {
        Wrong::Unusable("This server's sign-in leads to an address that it may not lead to.")
    })
}

struct Said {
    status: StatusCode,
    page: Value,
    came_from: Option<SocketAddr>,
}

async fn ask(request: RequestBuilder) -> Result<Said, Wrong> {
    ask_and_wait(request, LONGEST_WAIT).await
}

async fn ask_and_wait(request: RequestBuilder, longest: Duration) -> Result<Said, Wrong> {
    let asked = async {
        let answer = request.header(ACCEPT, JSON).send().await.ok()?;
        let (status, came_from) = (answer.status(), answer.remote_addr());
        let body = read(answer).await?;
        Some(Said {
            status,
            page: serde_json::from_slice(&body).unwrap_or_default(),
            came_from,
        })
    };
    let answered = timeout(longest, asked).await.ok().flatten();
    answered
        .filter(|said| !is_only_for_now(said.status))
        .ok_or(Wrong::NoAnswer)
}

async fn read(mut answer: Response) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(part) = answer.chunk().await.ok()? {
        if body.len() + part.len() > MOST_BYTES {
            return Some(Vec::new());
        }
        body.extend(part);
    }
    Some(body)
}

fn is_only_for_now(status: StatusCode) -> bool {
    status.is_server_error()
        || [
            StatusCode::REQUEST_TIMEOUT,
            StatusCode::TOO_EARLY,
            StatusCode::TOO_MANY_REQUESTS,
        ]
        .contains(&status)
}

fn text<'a>(page: &'a Value, name: &str) -> Option<&'a str> {
    page[name].as_str().filter(|text| !text.is_empty())
}

fn texts(page: &Value, name: &str) -> Vec<String> {
    let all = page[name].as_array().into_iter().flatten();
    all.filter_map(|one| one.as_str().map(Into::into)).collect()
}
