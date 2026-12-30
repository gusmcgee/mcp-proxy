//! How apps sign in through the browser, and what they get. It's the part of OAuth 2.1 that apps for MCP need.
//!
//! An app registers its name and gets an ID that holds it, so nothing is stored for whoever comes along. Then it opens
//! the approval page with its request. The answer takes the browser back to the app with a code, which the app swaps for
//! two tokens. One opens one profile for an hour. The other one gets the next two, once.

use crate::{
    api::{
        App, Problem,
        apps::{Approval, ConnectedApp, ProfileLogin},
    },
    http::unavailable,
    settings::Addresses,
    store::{Profile, Store, access::TOKEN_LASTS, hash},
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

/// The most characters in what an app calls itself.
const LONGEST_NAME: usize = 200;
/// The most characters in the name that you give an app.
const LONGEST_GIVEN: usize = 60;
/// The most characters in an app's ID. It has to fit into an address.
const LONGEST_ID: usize = 4000;
/// The most bytes in a registration.
const LARGEST_REGISTRATION: usize = 64 * 1024;

const ABOUT_PROFILE: &str = "/.well-known/oauth-protected-resource/p";

pub struct Access {
    store: Store,
    addresses: Addresses,
}

/// What an app says about itself. Nobody checks that it's true, and the approval page says so.
#[derive(Deserialize, Serialize)]
struct About {
    client_name: String,
    redirect_uris: Vec<String>,
}

/// What an app opened the approval page with, after all checks.
pub(crate) struct Request {
    pub app_id: String,
    /// What the app calls itself.
    says: String,
    pub profile: Profile,
    /// As the app wrote it, because it writes the same when it swaps the code.
    pub returns_to: String,
    /// The same, as a browser reads it.
    back: Url,
    /// The hash of a secret that only the app knows, and shows when it swaps the code.
    pub challenge: String,
    state: Option<String>,
}

/// What an app gets for a code or a renewal.
pub(crate) struct Tokens {
    pub access: String,
    /// Starts with what all renewal tokens of this access have in common.
    pub renewal: String,
}

/// Why an app gets no token, as OAuth calls it.
type Refused = &'static str;

impl Tokens {
    /// The first ones of an access.
    fn new() -> anyhow::Result<Self> {
        Ok(Self {
            access: BASE64.encode(random()?),
            renewal: BASE64.encode(random()?) + &BASE64.encode(random()?),
        })
    }

    /// The ones that follow this renewal token. The same salt always gives the same ones.
    ///
    /// Only the salt is stored, and it says nothing without the token.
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

impl Access {
    pub fn new(store: &Store, addresses: &Addresses) -> anyhow::Result<Self> {
        Ok(Self {
            store: store.clone(),
            addresses: addresses.clone(),
        })
    }

    /// What this request is for, or why it can't be approved. `query` is what the app opened the page with.
    ///
    /// Only for someone who is signed in.
    pub async fn asked(&self, query: &str) -> Result<Approval, Problem> {
        let request = self.checked(query).await?;
        let apps = self.apps(&request.profile.id).await?;
        let logins = request.profile.servers.into_iter();
        Ok(Approval {
            name: free_name(&request.says, &apps),
            says: request.says,
            profile: request.profile.name,
            returns_to: request.back.into(),
            logins: logins.map(|(name, _)| ProfileLogin { name }).collect(),
        })
    }

    /// Approves a request under this name, or declines it without one. Returns the address of the app, where the
    /// browser goes with the answer.
    pub async fn answer(&self, query: &str, name: Option<&str>) -> Result<String, Problem> {
        let request = self.checked(query).await?;
        let outcome = if let Some(name) = name {
            let name = name.trim();
            if !(1..=LONGEST_GIVEN).contains(&name.chars().count())
                || name.contains(char::is_control)
            {
                return Err(wrong_name(
                    "An app's name needs 1 to 60 characters, without tabs or line breaks.",
                ));
            }
            let code = BASE64.encode(random()?);
            if !self.store.approve(&request, name, &code).await? {
                // Either another answer to the same request was faster, or another app has the name.
                return Err(if self.store.was_approved(&request.challenge).await? {
                    wrong("This request was approved already.")
                } else {
                    wrong_name("This profile already has an app with this name.")
                });
            }
            ("code", code)
        } else {
            ("error", "access_denied".to_owned())
        };
        let mut back = request.back;
        let mut answer = back.query_pairs_mut();
        answer.append_pair(outcome.0, &outcome.1);
        if let Some(state) = &request.state {
            answer.append_pair("state", state);
        }
        // So the app notices when another server's answer reaches it.
        answer.append_pair("iss", &self.addresses.public);
        drop(answer);
        Ok(back.into())
    }

    async fn checked(&self, query: &str) -> Result<Request, Problem> {
        let mut fields =
            fields(query.as_bytes()).ok_or_else(|| wrong("The app's request is damaged."))?;
        let app_id = fields.remove("client_id").unwrap_or_default();
        let about =
            About::from_id(&app_id).ok_or_else(|| wrong("The app hasn't registered here."))?;
        let returns_to = fields.remove("redirect_uri").unwrap_or_default();
        let back = on_this_computer(&returns_to)
            .ok_or_else(|| wrong("The app doesn't return to this computer."))?;
        if !about.returns_to(&back) {
            return Err(wrong("The app didn't register where it returns to."));
        }
        let is = |name: &str, value: &str| fields.get(name).is_some_and(|it| it == value);
        if !is("response_type", "code")
            || !is("code_challenge_method", "S256")
            || fields.contains_key("scope")
        {
            return Err(wrong("The app asks for something that isn't offered."));
        }
        let challenge = fields.remove("code_challenge").unwrap_or_default();
        if !is_hash(&challenge) {
            return Err(wrong("The app's request is damaged."));
        }
        let id = fields.get("resource").and_then(|it| self.profile_id(it));
        let Some(profile) = self.store.profile(id.unwrap_or_default()).await? else {
            return Err(wrong("The app asks for a profile that doesn't exist."));
        };
        if self.store.was_approved(&challenge).await? {
            return Err(wrong("This request was approved already."));
        }
        Ok(Request {
            app_id,
            says: about.client_name,
            profile,
            returns_to,
            back,
            challenge,
            state: fields.remove("state"),
        })
    }

    /// The ID in the URL of a profile. Only the exact URL has one.
    fn profile_id<'a>(&self, url: &'a str) -> Option<&'a str> {
        let rest = url.strip_prefix(&self.addresses.public)?;
        rest.strip_prefix("/p/")?.strip_suffix("/mcp")
    }

    /// What an app gets for this form.
    async fn token(&self, form: &[u8]) -> anyhow::Result<Result<Value, Refused>> {
        let Some(fields) = fields(form) else {
            return Ok(Err("invalid_request"));
        };
        let field = |name: &str| fields.get(name).map(String::as_str);
        // An app takes `invalid_grant` as "sign in again", so a missing field is something else.
        let (Some(kind), Some(app)) = (field("grant_type"), field("client_id")) else {
            return Ok(Err("invalid_request"));
        };
        let profile = match field("resource") {
            Some(url) => match self.profile_id(url) {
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
                // Checked here and not before the approval, because only its hash was known there.
                if !is_verifier(verifier) {
                    return Ok(Err("invalid_grant"));
                }
                let tokens = Tokens::new()?;
                let challenge = BASE64.encode(hash(verifier));
                let swapped = self.store.swap(
                    code,
                    app,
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
                self.store.renew(renewal, app, profile, &random()?).await?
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

    /// The ID of the access that this token belongs to, if it opens this profile now.
    pub async fn verify(&self, profile: &str, token: &str) -> anyhow::Result<Option<String>> {
        self.store.verify(profile, token).await
    }

    /// Tells an app that isn't let in where it can sign in.
    pub fn challenge(&self, profile: &str) -> String {
        // Whoever asks chose the ID, and it must not end the header or the quotes.
        let id: String = form_urlencoded::byte_serialize(profile.as_bytes()).collect();
        let public = &self.addresses.public;
        format!("Bearer resource_metadata=\"{public}{ABOUT_PROFILE}/{id}/mcp\"")
    }

    /// The apps that may use this profile.
    pub async fn apps(&self, profile: &str) -> anyhow::Result<Vec<ConnectedApp>> {
        self.store.connected(profile).await
    }

    /// Ends an access, also one whose app hasn't come for it yet.
    pub async fn remove(&self, id: &str) -> anyhow::Result<()> {
        match id.parse() {
            Ok(id) => self.store.remove_access(id).await,
            Err(_) => Ok(()),
        }
    }
}

/// The request can't be approved at all.
fn wrong(sentence: &str) -> Problem {
    Problem(StatusCode::UNPROCESSABLE_ENTITY, sentence.to_owned())
}

/// It can be approved under another name. The page tells the two apart by the status.
fn wrong_name(sentence: &str) -> Problem {
    Problem(StatusCode::CONFLICT, sentence.to_owned())
}

/// What the app calls itself, with a number if one of these has that name already.
fn free_name(says: &str, apps: &[ConnectedApp]) -> String {
    let shortened = |space: usize| -> String { says.trim().chars().take(space).collect() };
    let numbered = (2..).map(|number| {
        let number = format!(" {number}");
        shortened(LONGEST_GIVEN - number.len())
            .trim_end()
            .to_owned()
            + &number
    });
    std::iter::once(shortened(LONGEST_GIVEN).trim_end().to_owned())
        .chain(numbered)
        .find(|name| apps.iter().all(|app| app.name != *name))
        .expect("numbers don't run out")
}

/// The fields of a query or a form, unless one is there twice or Postgres couldn't hold it. An empty one is like none.
fn fields(text: &[u8]) -> Option<HashMap<String, String>> {
    let mut fields = HashMap::new();
    for (name, value) in form_urlencoded::parse(text) {
        if value.contains('\0') || fields.insert(name.into(), value.into()).is_some() {
            return None;
        }
    }
    fields.retain(|_, value: &mut String| !value.is_empty());
    Some(fields)
}

impl About {
    /// What this registration says, or why it's refused.
    fn new(registration: &Value) -> Result<Self, Refused> {
        let name = registration["client_name"]
            .as_str()
            .unwrap_or("An app without a name");
        let addresses = registration["redirect_uris"].as_array();
        // An app may have more, such as for its website. Those are left out, which its answer says.
        let on_this_computer = |it: &Value| {
            let address = it.as_str()?;
            on_this_computer(address).map(|_| address.to_owned())
        };
        let about = Self {
            client_name: name.trim().to_owned(),
            redirect_uris: addresses
                .into_iter()
                .flatten()
                .filter_map(on_this_computer)
                .collect(),
        };
        if about.redirect_uris.is_empty() {
            return Err("invalid_redirect_uri");
        }
        let id = about.id();
        // The same check as when it comes back.
        Self::from_id(&id).ok_or("invalid_client_metadata")
    }

    fn id(&self) -> String {
        BASE64.encode(json!(self).to_string())
    }

    /// Anyone can make an ID without registering. It's no secret and no proof, so that gains nothing.
    fn from_id(id: &str) -> Option<Self> {
        let about: Self = serde_json::from_slice(&BASE64.decode(id).ok()?).ok()?;
        let name = &about.client_name;
        let fine = id.len() <= LONGEST_ID
            && !name.trim().is_empty()
            && name.chars().count() <= LONGEST_NAME
            && !name.chars().any(char::is_control);
        fine.then_some(about)
    }

    /// Whether the app registered this address. Its port may differ, because it takes a free one each time.
    fn returns_to(&self, back: &Url) -> bool {
        let but_the_port = |url: &Url| {
            let path = (url.path().to_owned(), url.query().map(str::to_owned));
            (url.host_str().map(str::to_owned), path)
        };
        let back = but_the_port(back);
        let mut registered = self
            .redirect_uris
            .iter()
            .filter_map(|it| on_this_computer(it));
        registered.any(|it| but_the_port(&it) == back)
    }
}

/// This address, if an app on the same computer as the browser waits there.
///
/// The browser gets exactly what this read, so it can't read it another way.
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

/// Whether this is a secret as OAuth wants it for a request. An app that's broken might send a short one.
fn is_verifier(text: &str) -> bool {
    let allowed = |it: u8| it.is_ascii_alphanumeric() || b"-._~".contains(&it);
    (43..=128).contains(&text.len()) && text.bytes().all(allowed)
}

/// Whether this looks like a SHA-256 in base64url.
fn is_hash(text: &str) -> bool {
    let allowed = |it: u8| it.is_ascii_alphanumeric() || matches!(it, b'-' | b'_');
    text.len() == 43 && text.bytes().all(allowed)
}

/// What a new code or token is made of, so that nobody can guess it.
fn random() -> anyhow::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).context("the system gives no random numbers")?;
    Ok(bytes)
}

/// The parts of the sign-in that apps call themselves.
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
        .route("/oauth/authorize", get(approval_page))
        .route("/oauth/token", post(token))
        .route("/oauth/revoke", post(revoke))
        .route(
            "/oauth/register",
            post(register).layer(DefaultBodyLimit::max(LARGEST_REGISTRATION)),
        )
}

/// Says where to sign in for a profile. It says that for any ID, so nobody learns here which ones exist.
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
        // The answer comes from the approval page, on another port. Without this, an app can refuse that.
        "authorization_response_iss_parameter_supported": true,
    }))
}

/// The approval page is on the dashboard's port, but some apps only take addresses that all start like the public one.
async fn approval_page(State(app): State<Arc<App>>, RawQuery(query): RawQuery) -> Redirect {
    let dashboard = &app.addresses.dashboard;
    Redirect::to(&format!(
        "{dashboard}/approve?{}",
        query.unwrap_or_default()
    ))
}

/// Gives an app its ID. Anyone who reaches the address can have one. It opens nothing before someone approves it.
async fn register(details: Result<Json<Value>, JsonRejection>) -> Response {
    let about = match details {
        Ok(Json(details)) => About::new(&details),
        Err(_) => Err("invalid_client_metadata"),
    };
    let (status, answer) = match about {
        Ok(about) => {
            let answer = json!({
                "client_id": about.id(),
                "client_name": about.client_name,
                "redirect_uris": about.redirect_uris,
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
    let (status, answer) = match app.access.token(&form).await {
        Ok(Ok(tokens)) => (StatusCode::OK, tokens),
        Ok(Err(error)) => (StatusCode::BAD_REQUEST, json!({ "error": error })),
        // An app would take a refusal as "sign in again".
        Err(error) => return unavailable(&error),
    };
    (status, [(CACHE_CONTROL, "no-store")], Json(answer)).into_response()
}

/// Ends the access of an app that signs out.
async fn revoke(State(app): State<Arc<App>>, RawForm(form): RawForm) -> Response {
    let fields = fields(&form).unwrap_or_default();
    let Some(token) = fields.get("token") else {
        let answer = Json(json!({ "error": "invalid_request" }));
        return (StatusCode::BAD_REQUEST, answer).into_response();
    };
    // A wrong token is no error, because it opens nothing either way.
    let app_id = fields.get("client_id").map(String::as_str);
    match app.store.revoke(token, app_id).await {
        Ok(()) => StatusCode::OK.into_response(),
        Err(error) => unavailable(&error),
    }
}

/// Deletes what has expired.
pub async fn tidy(app: &App) -> anyhow::Result<()> {
    app.store.tidy_access().await
}
