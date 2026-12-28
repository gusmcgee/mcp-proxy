//! The dashboard's password, and who is signed in with it.

use super::{App, Body, Problem, Refusal, Shared};
use crate::{clock, store::Store};
use anyhow::anyhow;
use argon2::{
    Argon2,
    password_hash::{Error, PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use axum::{
    Json,
    body::Bytes,
    extract::Request,
    http::{
        HeaderMap, StatusCode,
        header::{COOKIE, SET_COOKIE},
    },
    middleware::Next,
    response::{AppendHeaders, IntoResponse, Response},
};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use tokio::{sync::Mutex, task::spawn_blocking};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

const COOKIE_NAME: &str = "__Host-session";
/// How long a session lasts after its last use.
const SESSION: Duration = Duration::days(30);
/// 400 days, the longest that browsers keep a cookie. When a session ends is only decided here.
const LONGEST: u32 = 400 * 24 * 60 * 60;
/// So many wrong passwords are allowed in this time, whoever sends them.
const GUESSES: u32 = 5;
const GUESSING: Duration = Duration::minutes(1);

pub struct Password {
    /// Held while a password is checked, so guesses sent at once are counted one by one.
    guesses: Mutex<Guesses>,
}

struct Guesses {
    /// When the first wrong one came.
    since: OffsetDateTime,
    wrong: u32,
}

impl Password {
    /// As long as there's no password, this makes a new code for the first visit and logs it.
    pub async fn start(store: &Store) -> anyhow::Result<Self> {
        let code = new_code()?;
        if store.offer_code(&code).await? {
            tracing::info!("{}", announce(&code));
        }
        let guesses = Guesses {
            since: clock::now(),
            wrong: 0,
        };
        Ok(Self {
            guesses: Mutex::new(guesses),
        })
    }
}

/// Forgets the password, and signs everyone out. Returns a sentence with the code that sets a new one.
pub async fn reset(store: &Store) -> anyhow::Result<String> {
    let code = new_code()?;
    store.reset_password(&code).await?;
    Ok(announce(&code))
}

fn announce(code: &str) -> String {
    format!("The one-time code for the dashboard is {code}")
}

fn new_code() -> anyhow::Result<String> {
    // 32 letters and digits, so each byte picks any of them equally often. None looks like another.
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut random = [0; 20];
    getrandom::fill(&mut random)?;
    Ok(random
        .iter()
        .map(|byte| char::from(LETTERS[usize::from(byte % 32)]))
        .collect())
}

fn new_session() -> anyhow::Result<String> {
    let mut random = vec![0; 32];
    getrandom::fill(&mut random)?;
    Ok(format!("{:x}", Bytes::from(random)))
}

/// An answer that makes the browser keep this session for so many seconds.
fn answer(session: &str, seconds: u32) -> impl IntoResponse + use<> {
    let cookie = format!(
        "{COOKIE_NAME}={session}; Max-Age={seconds}; Path=/; Secure; HttpOnly; SameSite=Lax"
    );
    (
        StatusCode::NO_CONTENT,
        AppendHeaders([(SET_COOKIE, cookie)]),
    )
}

#[derive(Serialize, ToSchema)]
pub struct State {
    #[schema(inline)]
    state: Stage,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum Stage {
    /// There's no password yet.
    FirstVisit,
    SignedOut,
    SignedIn,
}

#[derive(Deserialize, ToSchema)]
pub struct NewPassword {
    /// The one from the log.
    #[schema(value_type = String)]
    code: SecretString,
    #[schema(value_type = String)]
    password: SecretString,
}

#[derive(Deserialize, ToSchema)]
pub struct SignIn {
    #[schema(value_type = String)]
    password: SecretString,
}

pub fn routes() -> OpenApiRouter<std::sync::Arc<App>> {
    OpenApiRouter::new()
        .routes(routes!(state))
        .routes(routes!(set_password))
        .routes(routes!(sign_in, sign_out))
}

/// Lets a request through if it's from someone who is signed in.
pub async fn signed_in(
    axum::extract::State(app): Shared,
    request: Request,
    next: Next,
) -> Response {
    match check(&app, request.headers()).await {
        Ok(()) => next.run(request).await,
        Err(problem) => problem.into_response(),
    }
}

/// The one check for everything that needs the password.
async fn check(app: &App, headers: &HeaderMap) -> Result<(), Problem> {
    let Some(session) = session(headers) else {
        return Err(signed_out());
    };
    let now = clock::now();
    if app.store.use_session(session, now - SESSION, now).await? {
        Ok(())
    } else {
        Err(signed_out())
    }
}

fn signed_out() -> Problem {
    Problem(StatusCode::UNAUTHORIZED, "Sign in first.".to_owned())
}

/// The session that the request's cookie names, whether it still lasts or not.
fn session(headers: &HeaderMap) -> Option<&str> {
    // Other apps on the same machine may have set cookies too, with anything in them.
    headers
        .get_all(COOKIE)
        .iter()
        .flat_map(|cookies| cookies.as_bytes().split(|byte| *byte == b';'))
        .filter_map(|cookie| str::from_utf8(cookie).ok()?.trim().split_once('='))
        .find_map(|(name, value)| (name == COOKIE_NAME).then_some(value))
}

/// Which page to show.
#[utoipa::path(get, path = "/api/state", responses((status = OK, body = State), (status = "default", body = Refusal)))]
async fn state(
    axum::extract::State(app): Shared,
    headers: HeaderMap,
) -> Result<Json<State>, Problem> {
    let state = match check(&app, &headers).await {
        Ok(()) => Stage::SignedIn,
        Err(Problem(StatusCode::UNAUTHORIZED, _)) => match app.store.password().await? {
            None => Stage::FirstVisit,
            Some(_) => Stage::SignedOut,
        },
        Err(problem) => return Err(problem),
    };
    Ok(Json(State { state }))
}

/// Set the first password.
#[utoipa::path(post, path = "/api/password", request_body = NewPassword, responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn set_password(
    axum::extract::State(app): Shared,
    Body(NewPassword { code, password }): Body<NewPassword>,
) -> Result<impl IntoResponse, Problem> {
    let wrong_code = || {
        let sentence =
            "That code is wrong or was already used. Look for the newest one in the log.";
        Problem(StatusCode::FORBIDDEN, sentence.to_owned())
    };
    if password.expose_secret().chars().count() < 8 {
        let sentence = "The password needs at least 8 characters.";
        return Err(Problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            sentence.to_owned(),
        ));
    }
    // Hashing takes a lot of work, so nobody gets it without the code.
    if !app.store.code_works(code.expose_secret()).await? {
        return Err(wrong_code());
    }
    let hash = hash(password).await?;
    let session = new_session()?;
    let code = code.expose_secret();
    let done = app
        .store
        .set_password(code, &hash, &session, clock::now())
        .await?;
    if done {
        Ok(answer(&session, LONGEST))
    } else {
        Err(wrong_code())
    }
}

#[utoipa::path(post, path = "/api/session", request_body = SignIn, responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn sign_in(
    axum::extract::State(app): Shared,
    Body(SignIn { password }): Body<SignIn>,
) -> Result<impl IntoResponse, Problem> {
    let refuse = |sentence: &str| Problem(StatusCode::FORBIDDEN, sentence.to_owned());
    let Some(hash) = app.store.password().await? else {
        return Err(refuse(
            "There's no password yet. Reload the page to set one.",
        ));
    };
    let mut guesses = app.password.guesses.lock().await;
    let now = clock::now();
    // The clock may also have been set back.
    if !(Duration::ZERO..GUESSING).contains(&(now - guesses.since)) {
        guesses.wrong = 0;
    }
    if guesses.wrong == GUESSES {
        let sentence = "Too many wrong passwords. Wait a minute, then try again.";
        return Err(Problem(StatusCode::TOO_MANY_REQUESTS, sentence.to_owned()));
    }
    if guesses.wrong == 0 {
        guesses.since = now;
    }
    // It counts as wrong until it turns out right, also if the browser hangs up before that.
    guesses.wrong += 1;
    if !is_right(password, hash.clone()).await? {
        return Err(refuse("That password is wrong."));
    }
    guesses.wrong -= 1;
    drop(guesses);
    let session = new_session()?;
    if app.store.add_session(&hash, &session, clock::now()).await? {
        Ok(answer(&session, LONGEST))
    } else {
        Err(refuse(
            "The password has just been reset. Reload the page to set a new one.",
        ))
    }
}

#[utoipa::path(delete, path = "/api/session", responses((status = NO_CONTENT), (status = "default", body = Refusal)))]
async fn sign_out(
    axum::extract::State(app): Shared,
    headers: HeaderMap,
) -> Result<impl IntoResponse, Problem> {
    check(&app, &headers).await?;
    if let Some(session) = session(&headers) {
        app.store.end_session(session).await?;
    }
    Ok(answer("", 0))
}

/// Hashes a new password. Both this and checking one keep a processor busy, so other requests mustn't wait for them.
async fn hash(password: SecretString) -> anyhow::Result<String> {
    let hash = spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.expose_secret().as_bytes())
            .map(|hash: PasswordHash| hash.to_string())
    });
    hash.await?
        .map_err(|error| anyhow!("the password can't be hashed: {error}"))
}

async fn is_right(password: SecretString, hash: String) -> anyhow::Result<bool> {
    let checked = spawn_blocking(move || {
        let hash = PasswordHash::new(&hash)?;
        Argon2::default().verify_password(password.expose_secret().as_bytes(), &hash)
    });
    match checked.await? {
        Ok(()) => Ok(true),
        Err(Error::PasswordInvalid) => Ok(false),
        Err(error) => Err(anyhow!("the password can't be checked: {error}")),
    }
}

/// Deletes what has expired.
pub async fn tidy(app: &App) -> anyhow::Result<()> {
    app.store.delete_old_sessions(clock::now() - SESSION).await
}
