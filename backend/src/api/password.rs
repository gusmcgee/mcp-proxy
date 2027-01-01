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
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    middleware::Next,
    response::{IntoResponse, Response},
};
use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};
use time::{Duration, OffsetDateTime};
use tokio::{sync::Mutex, task::spawn_blocking};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

const SESSION_LASTS_UNUSED: Duration = Duration::days(30);
const WRONG_GUESSES_ALLOWED_IN_TOTAL: u32 = 5;
const WRONG_GUESSES_COUNT_FOR: Duration = Duration::minutes(1);

pub struct Password {
    guesses: Mutex<Guesses>,
}

struct Guesses {
    first_wrong_at: OffsetDateTime,
    wrong: u32,
}

impl Password {
    pub async fn start(store: &Store) -> anyhow::Result<Self> {
        let code = new_code()?;
        if store.offer_code(&code).await? {
            tracing::info!("{}", announce(&code));
        }
        let guesses = Guesses {
            first_wrong_at: clock::now(),
            wrong: 0,
        };
        Ok(Self {
            guesses: Mutex::new(guesses),
        })
    }
}

pub async fn reset(store: &Store) -> anyhow::Result<String> {
    let code = new_code()?;
    store.reset_password(&code).await?;
    Ok(announce(&code))
}

fn announce(code: &str) -> String {
    format!("The one-time code for the dashboard is {code}")
}

fn new_code() -> anyhow::Result<String> {
    const NONE_LOOKS_LIKE_ANOTHER: &[u8] = b"abcdefghijkmnpqrstuvwxyz23456789";
    const LETTERS: usize = NONE_LOOKS_LIKE_ANOTHER.len();
    const {
        assert!(
            256 % LETTERS == 0,
            "a random byte has to pick each letter equally often"
        );
    }
    let mut random = [0; 20];
    getrandom::fill(&mut random)?;
    Ok(random
        .iter()
        .map(|byte| char::from(NONE_LOOKS_LIKE_ANOTHER[usize::from(*byte) % LETTERS]))
        .collect())
}

fn new_secret() -> anyhow::Result<String> {
    let mut random = vec![0; 32];
    getrandom::fill(&mut random)?;
    Ok(format!("{:x}", Bytes::from(random)))
}

#[derive(Serialize, ToSchema)]
pub struct Session {
    secret: String,
}

#[derive(Serialize, ToSchema)]
pub struct State {
    #[schema(inline)]
    state: Stage,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
enum Stage {
    FirstVisit,
    SignedOut,
    SignedIn,
}

#[derive(Deserialize, ToSchema)]
pub struct NewPassword {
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

pub async fn require_session(
    axum::extract::State(app): Shared,
    request: Request,
    next: Next,
) -> Response {
    match check_session(&app, request.headers()).await {
        Ok(()) => next.run(request).await,
        Err(problem) => problem.into_response(),
    }
}

async fn check_session(app: &App, headers: &HeaderMap) -> Result<(), Problem> {
    let Some(secret) = unchecked_secret(headers) else {
        return Err(signed_out());
    };
    let now = clock::now();
    if app
        .store
        .use_session(secret, now - SESSION_LASTS_UNUSED, now)
        .await?
    {
        Ok(())
    } else {
        Err(signed_out())
    }
}

fn signed_out() -> Problem {
    Problem(StatusCode::UNAUTHORIZED, "Sign in first.".to_owned())
}

pub(super) fn secret_of_the_session(headers: &HeaderMap) -> Result<&str, Problem> {
    unchecked_secret(headers).ok_or_else(signed_out)
}

fn unchecked_secret(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?;
    value.to_str().ok()?.strip_prefix("Bearer ")
}

#[utoipa::path(get, path = "/api/state", responses((status = OK, body = State), (status = "default", body = Refusal)))]
async fn state(
    axum::extract::State(app): Shared,
    headers: HeaderMap,
) -> Result<Json<State>, Problem> {
    let state = match check_session(&app, &headers).await {
        Ok(()) => Stage::SignedIn,
        Err(Problem(StatusCode::UNAUTHORIZED, _)) => match app.store.password().await? {
            None => Stage::FirstVisit,
            Some(_) => Stage::SignedOut,
        },
        Err(problem) => return Err(problem),
    };
    Ok(Json(State { state }))
}

#[utoipa::path(post, path = "/api/password", request_body = NewPassword, responses((status = OK, body = Session), (status = "default", body = Refusal)))]
async fn set_password(
    axum::extract::State(app): Shared,
    Body(NewPassword { code, password }): Body<NewPassword>,
) -> Result<Json<Session>, Problem> {
    let wrong_code = || {
        let sentence = "That code is wrong or was already used. Use the newest one, or restart the backend to get another.";
        Problem(StatusCode::FORBIDDEN, sentence.to_owned())
    };
    if password.expose_secret().chars().count() < 8 {
        let sentence = "The password needs at least 8 characters.";
        return Err(Problem(
            StatusCode::UNPROCESSABLE_ENTITY,
            sentence.to_owned(),
        ));
    }
    if !app.store.code_works(code.expose_secret()).await? {
        return Err(wrong_code());
    }
    let hash = hash(password).await?;
    let secret = new_secret()?;
    let code = code.expose_secret();
    let done = app
        .store
        .set_password(code, &hash, &secret, clock::now())
        .await?;
    if done {
        Ok(Json(Session { secret }))
    } else {
        Err(wrong_code())
    }
}

#[utoipa::path(post, path = "/api/session", request_body = SignIn, responses((status = OK, body = Session), (status = "default", body = Refusal)))]
async fn sign_in(
    axum::extract::State(app): Shared,
    Body(SignIn { password }): Body<SignIn>,
) -> Result<Json<Session>, Problem> {
    let refuse = |sentence: &str| Problem(StatusCode::FORBIDDEN, sentence.to_owned());
    let Some(hash) = app.store.password().await? else {
        return Err(refuse(
            "There's no password yet. Reload the page to set one.",
        ));
    };
    let mut guesses = app.password.guesses.lock().await;
    let now = clock::now();
    if !(Duration::ZERO..WRONG_GUESSES_COUNT_FOR).contains(&(now - guesses.first_wrong_at)) {
        guesses.wrong = 0;
    }
    if guesses.wrong == WRONG_GUESSES_ALLOWED_IN_TOTAL {
        let sentence = "Too many wrong passwords. Wait a minute, then try again.";
        return Err(Problem(StatusCode::TOO_MANY_REQUESTS, sentence.to_owned()));
    }
    if guesses.wrong == 0 {
        guesses.first_wrong_at = now;
    }
    guesses.wrong += 1;
    if !is_right(password, hash.clone()).await? {
        return Err(refuse("That password is wrong."));
    }
    guesses.wrong -= 1;
    drop(guesses);
    let secret = new_secret()?;
    if app.store.add_session(&hash, &secret, clock::now()).await? {
        Ok(Json(Session { secret }))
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
) -> Result<StatusCode, Problem> {
    check_session(&app, &headers).await?;
    if let Some(secret) = unchecked_secret(&headers) {
        app.store.end_session(secret).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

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

pub async fn tidy(app: &App) -> anyhow::Result<()> {
    app.store
        .delete_old_sessions(clock::now() - SESSION_LASTS_UNUSED)
        .await
}
