use crate::{
    api::{
        App, Problem,
        apps::{Approval, ConnectedApp, ProfileLogin},
    },
    http::unavailable,
    store::{Profile, access::TOKEN_LASTS, hash},
};
use anyhow::Context;
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, RawForm, RawQuery, State, rejection::JsonRejection},
    http::{StatusCode, header::CACHE_CONTROL},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{Ipv4Addr, Ipv6Addr},
    sync::Arc,
};
use url::{Host, Url, form_urlencoded};

const LONGEST_CLAIMED_NAME: usize = 200;
const LONGEST_GIVEN_NAME: usize = 60;
const LONGEST_ID_IN_A_URL: usize = 4000;
const MOST_BYTES_TO_REGISTER: usize = 64 * 1024;

const ABOUT_PROFILE: &str = "/.well-known/oauth-protected-resource/p";

#[derive(Deserialize, Serialize)]
struct UncheckedClaims {
    client_name: String,
    redirect_uris: Vec<String>,
}

pub(crate) struct Request {
    pub app_id: String,
    claimed_name: String,
    pub profile: Profile,
    pub returns_to: String,
    browser_returns_to: Url,
    pub challenge: String,
    state: Option<String>,
}

pub(crate) struct Tokens {
    pub access: String,
    pub renewal: String,
}

type OauthError = &'static str;

impl Tokens {
    fn first() -> anyhow::Result<Self> {
        let family = BASE64.encode(unguessable()?);
        Ok(Self {
            access: BASE64.encode(unguessable()?),
            renewal: family + &BASE64.encode(unguessable()?),
        })
    }

    pub fn after(family: &str, renewal: &str, salt: &[u8]) -> Self {
        let next =
            |kind: &[u8]| BASE64.encode(Sha256::digest([salt, kind, renewal.as_bytes()].concat()));
        Self {
            access: next(b"access"),
            renewal: family.to_owned() + &next(b"renewal"),
        }
    }

    pub fn family(&self) -> &str {
        Self::family_of(&self.renewal).unwrap_or_default()
    }

    pub fn family_of(renewal: &str) -> Option<&str> {
        renewal.get(..43)
    }
}

pub enum Decision<'a> {
    ApproveAs(&'a str),
    Decline,
}

pub async fn asked(app: &App, query: &str) -> Result<Approval, Problem> {
    let request = checked(app, query).await?;
    let apps = app.store.connected(&request.profile.id).await?;
    let can_change = app.store.can_change(&request.profile.id).await?;
    let logins = app.store.logins(&request.profile.id).await?.into_iter();
    Ok(Approval {
        name: free_name(&request.claimed_name, &apps),
        says: request.claimed_name,
        profile: request.profile.name,
        returns_to: request.browser_returns_to.into(),
        logins: logins
            .map(|login| ProfileLogin { name: login.label })
            .collect(),
        can_change,
    })
}

pub async fn answer(app: &App, query: &str, decision: Decision<'_>) -> Result<String, Problem> {
    let request = checked(app, query).await?;
    let outcome = if let Decision::ApproveAs(name) = decision {
        let name = name.trim();
        if !(1..=LONGEST_GIVEN_NAME).contains(&name.chars().count())
            || name.contains(char::is_control)
        {
            return Err(needs_another_name(
                "An app's name needs 1 to 60 characters, without tabs or line breaks.",
            ));
        }
        let code = BASE64.encode(unguessable()?);
        if !app.store.approve(&request, name, &code).await? {
            return Err(if app.store.was_approved(&request.challenge).await? {
                cant_be_approved("This request was approved already.")
            } else {
                needs_another_name("This profile already has an app with this name.")
            });
        }
        ("code", code)
    } else {
        ("error", "access_denied".to_owned())
    };
    let mut goes_to = request.browser_returns_to;
    let mut answer = goes_to.query_pairs_mut();
    answer.append_pair(outcome.0, &outcome.1);
    if let Some(state) = &request.state {
        answer.append_pair("state", state);
    }
    answer.append_pair("iss", &app.addresses.public);
    drop(answer);
    Ok(goes_to.into())
}

async fn checked(app: &App, query: &str) -> Result<Request, Problem> {
    let mut fields = fields(query.as_bytes())
        .ok_or_else(|| cant_be_approved("The app's request is damaged."))?;
    let app_id = fields.remove("client_id").unwrap_or_default();
    let claims = UncheckedClaims::from_id(&app_id)
        .ok_or_else(|| cant_be_approved("The app hasn't registered here."))?;
    let returns_to = fields.remove("redirect_uri").unwrap_or_default();
    let browser_returns_to = on_this_computer(&returns_to)
        .ok_or_else(|| cant_be_approved("The app doesn't return to this computer."))?;
    if !claims.registered_except_port(&browser_returns_to) {
        return Err(cant_be_approved(
            "The app didn't register where it returns to.",
        ));
    }
    let is = |name: &str, value: &str| fields.get(name).is_some_and(|it| it == value);
    if !is("response_type", "code")
        || !is("code_challenge_method", "S256")
        || fields.contains_key("scope")
    {
        return Err(cant_be_approved(
            "The app asks for something that isn't offered.",
        ));
    }
    let challenge = fields.remove("code_challenge").unwrap_or_default();
    if !is_base64url_sha256(&challenge) {
        return Err(cant_be_approved("The app's request is damaged."));
    }
    let id = fields.get("resource").and_then(|it| profile_id(app, it));
    let Some(profile) = app.store.profile(id.unwrap_or_default()).await? else {
        return Err(cant_be_approved(
            "The app asks for a profile that doesn't exist.",
        ));
    };
    if app.store.was_approved(&challenge).await? {
        return Err(cant_be_approved("This request was approved already."));
    }
    Ok(Request {
        app_id,
        claimed_name: claims.client_name,
        profile,
        returns_to,
        browser_returns_to,
        challenge,
        state: fields.remove("state"),
    })
}

fn profile_id<'a>(app: &App, url: &'a str) -> Option<&'a str> {
    let rest = url.strip_prefix(&app.addresses.public)?;
    rest.strip_prefix("/p/")?.strip_suffix("/mcp")
}

async fn tokens_for(app: &App, form: &[u8]) -> anyhow::Result<Result<Value, OauthError>> {
    let Some(fields) = fields(form) else {
        return Ok(Err("invalid_request"));
    };
    let field = |name: &str| fields.get(name).map(String::as_str);
    let (Some(kind), Some(app_id)) = (field("grant_type"), field("client_id")) else {
        return Ok(Err("invalid_request"));
    };
    let profile = match field("resource") {
        Some(url) => match profile_id(app, url) {
            Some(id) => Some(id),
            None => return Ok(Err("invalid_target")),
        },
        None => None,
    };
    let tokens = match kind {
        "authorization_code" => {
            let (Some(code), Some(verifier)) = (field("code"), field("code_verifier")) else {
                return Ok(Err("invalid_request"));
            };
            if !is_valid_verifier(verifier) {
                return Ok(Err("invalid_grant"));
            }
            let tokens = Tokens::first()?;
            let challenge = BASE64.encode(hash(verifier));
            let swapped = app.store.swap(
                code,
                app_id,
                field("redirect_uri"),
                &challenge,
                profile,
                &tokens,
            );
            swapped.await?.then_some(tokens)
        }
        "refresh_token" => {
            let Some(renewal) = field("refresh_token") else {
                return Ok(Err("invalid_request"));
            };
            app.store
                .renew(renewal, app_id, profile, &unguessable()?)
                .await?
        }
        _ => return Ok(Err("unsupported_grant_type")),
    };
    let answer = tokens.map(|tokens| {
        json!({
            "access_token": tokens.access,
            "refresh_token": tokens.renewal,
            "token_type": "Bearer",
            "expires_in": TOKEN_LASTS.whole_seconds(),
        })
    });
    Ok(answer.ok_or("invalid_grant"))
}

pub fn www_authenticate(app: &App, profile: &str) -> String {
    let quotable_id: String = form_urlencoded::byte_serialize(profile.as_bytes()).collect();
    let public = &app.addresses.public;
    format!("Bearer resource_metadata=\"{public}{ABOUT_PROFILE}/{quotable_id}/mcp\"")
}

fn cant_be_approved(sentence: &str) -> Problem {
    Problem(StatusCode::UNPROCESSABLE_ENTITY, sentence.to_owned())
}

fn needs_another_name(sentence: &str) -> Problem {
    Problem(StatusCode::CONFLICT, sentence.to_owned())
}

fn free_name(claimed: &str, apps: &[ConnectedApp]) -> String {
    let shortened = |space: usize| -> String { claimed.trim().chars().take(space).collect() };
    let numbered = (2..).map(|number| {
        let number = format!(" {number}");
        shortened(LONGEST_GIVEN_NAME - number.len())
            .trim_end()
            .to_owned()
            + &number
    });
    std::iter::once(shortened(LONGEST_GIVEN_NAME).trim_end().to_owned())
        .chain(numbered)
        .find(|name| apps.iter().all(|app| app.name != *name))
        .expect("numbers don't run out")
}

fn fields(text: &[u8]) -> Option<HashMap<String, String>> {
    let mut fields = HashMap::new();
    for (name, value) in form_urlencoded::parse(text) {
        let postgres_can_hold_it = !value.contains('\0');
        let twice = fields.insert(name.into(), value.into()).is_some();
        if twice || !postgres_can_hold_it {
            return None;
        }
    }
    fields.retain(|_, value: &mut String| !value.is_empty());
    Some(fields)
}

impl UncheckedClaims {
    fn from_registration(registration: &Value) -> Result<Self, OauthError> {
        let name = registration["client_name"]
            .as_str()
            .unwrap_or("An app without a name");
        let addresses = registration["redirect_uris"].as_array();
        let on_this_computer = |it: &Value| {
            let address = it.as_str()?;
            on_this_computer(address).map(|_| address.to_owned())
        };
        let claims = Self {
            client_name: name.trim().to_owned(),
            redirect_uris: addresses
                .into_iter()
                .flatten()
                .filter_map(on_this_computer)
                .collect(),
        };
        if claims.redirect_uris.is_empty() {
            return Err("invalid_redirect_uri");
        }
        Self::from_id(&claims.id()).ok_or("invalid_client_metadata")
    }

    fn id(&self) -> String {
        BASE64.encode(json!(self).to_string())
    }

    fn from_id(id: &str) -> Option<Self> {
        let claims: Self = serde_json::from_slice(&BASE64.decode(id).ok()?).ok()?;
        let name = &claims.client_name;
        let fine = id.len() <= LONGEST_ID_IN_A_URL
            && !name.trim().is_empty()
            && name.chars().count() <= LONGEST_CLAIMED_NAME
            && !name.chars().any(char::is_control);
        fine.then_some(claims)
    }

    fn registered_except_port(&self, address: &Url) -> bool {
        let but_the_port = |url: &Url| {
            let path = (url.path().to_owned(), url.query().map(str::to_owned));
            (url.host_str().map(str::to_owned), path)
        };
        let address = but_the_port(address);
        let mut registered = self
            .redirect_uris
            .iter()
            .filter_map(|it| on_this_computer(it));
        registered.any(|it| but_the_port(&it) == address)
    }
}

fn on_this_computer(address: &str) -> Option<Url> {
    let url = Url::parse(address).ok()?;
    let here = match url.host()? {
        Host::Domain(name) => name == "localhost",
        Host::Ipv4(ip) => ip == Ipv4Addr::LOCALHOST,
        Host::Ipv6(ip) => ip == Ipv6Addr::LOCALHOST,
    };
    let plain = url.username().is_empty() && url.password().is_none() && url.fragment().is_none();
    (here && plain && url.scheme() == "http").then_some(url)
}

fn is_valid_verifier(text: &str) -> bool {
    let allowed = |it: u8| it.is_ascii_alphanumeric() || b"-._~".contains(&it);
    (43..=128).contains(&text.len()) && text.bytes().all(allowed)
}

fn is_base64url_sha256(text: &str) -> bool {
    let allowed = |it: u8| it.is_ascii_alphanumeric() || matches!(it, b'-' | b'_');
    text.len() == 43 && text.bytes().all(allowed)
}

pub(crate) fn unguessable() -> anyhow::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).context("the system gives no random numbers")?;
    Ok(bytes)
}

pub fn routes() -> Router<Arc<App>> {
    Router::new()
        .route(
            &format!("{ABOUT_PROFILE}/{{profile}}/mcp"),
            get(about_profile),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(about_sign_in),
        )
        .route("/oauth/authorize", get(redirect_to_approval_page))
        .route("/oauth/token", post(token))
        .route("/oauth/revoke", post(revoke))
        .route(
            "/oauth/register",
            post(register).layer(DefaultBodyLimit::max(MOST_BYTES_TO_REGISTER)),
        )
}

async fn about_profile(State(app): State<Arc<App>>, Path(profile): Path<String>) -> Json<Value> {
    Json(json!({
        "resource": app.addresses.profile(&profile),
        "authorization_servers": [app.addresses.public],
        "bearer_methods_supported": ["header"],
    }))
}

async fn about_sign_in(State(app): State<Arc<App>>) -> Json<Value> {
    let public = &app.addresses.public;
    Json(json!({
        "issuer": public,
        "authorization_endpoint": format!("{public}/oauth/authorize"),
        "token_endpoint": format!("{public}/oauth/token"),
        "revocation_endpoint": format!("{public}/oauth/revoke"),
        "registration_endpoint": format!("{public}/oauth/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "token_endpoint_auth_methods_supported": ["none"],
        "revocation_endpoint_auth_methods_supported": ["none"],
        "authorization_response_iss_parameter_supported": true,
    }))
}

async fn redirect_to_approval_page(
    State(app): State<Arc<App>>,
    RawQuery(query): RawQuery,
) -> Redirect {
    let dashboard = &app.addresses.dashboard;
    Redirect::to(&format!(
        "{dashboard}/approve?{}",
        query.unwrap_or_default()
    ))
}

async fn register(details: Result<Json<Value>, JsonRejection>) -> Response {
    let claims = match details {
        Ok(Json(details)) => UncheckedClaims::from_registration(&details),
        Err(_) => Err("invalid_client_metadata"),
    };
    let (status, answer) = match claims {
        Ok(claims) => {
            let answer = json!({
                "client_id": claims.id(),
                "client_name": claims.client_name,
                "redirect_uris": claims.redirect_uris,
                "grant_types": ["authorization_code", "refresh_token"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
            });
            (StatusCode::CREATED, answer)
        }
        Err(error) => (StatusCode::BAD_REQUEST, json!({ "error": error })),
    };
    (status, [(CACHE_CONTROL, "no-store")], Json(answer)).into_response()
}

async fn token(State(app): State<Arc<App>>, RawForm(form): RawForm) -> Response {
    let (status, answer) = match tokens_for(&app, &form).await {
        Ok(Ok(tokens)) => (StatusCode::OK, tokens),
        Ok(Err(error)) => (StatusCode::BAD_REQUEST, json!({ "error": error })),
        Err(error) => return unavailable(&error),
    };
    (status, [(CACHE_CONTROL, "no-store")], Json(answer)).into_response()
}

async fn revoke(State(app): State<Arc<App>>, RawForm(form): RawForm) -> Response {
    let fields = fields(&form).unwrap_or_default();
    let Some(token) = fields.get("token") else {
        let answer = Json(json!({ "error": "invalid_request" }));
        return (StatusCode::BAD_REQUEST, answer).into_response();
    };
    let app_id = fields.get("client_id").map(String::as_str);
    match app.store.revoke(token, app_id).await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(error) => unavailable(&error),
    }
}

pub async fn tidy(app: &App) -> anyhow::Result<()> {
    app.store.tidy_access().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_salt_alone_doesnt_give_the_next_tokens() {
        let tokens = |renewal: &str, salt: &[u8]| {
            let next = Tokens::after("family", renewal, salt);
            [next.access, next.renewal]
        };
        let right = tokens("renewal", b"salt");
        assert_eq!(tokens("renewal", b"salt"), right);
        for wrong in [tokens("", b"salt"), tokens("renewal", b"")] {
            assert!(right.iter().all(|token| !wrong.contains(token)));
        }
    }
}
