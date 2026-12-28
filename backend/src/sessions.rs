//! The service behind the profiles' URLs, and who may use which session.
//!
//! Apps on the newest version have no sessions. Older ones need one, because a server's question only reaches them as a
//! request of our own.

use crate::{api::App, callers::Caller, http::unavailable, proxy::Proxy, upstream::MAX_MESSAGE};
use axum::{
    Extension, Router,
    extract::{Request, State},
    http::{HeaderValue, StatusCode},
    middleware::{Next, from_fn_with_state},
    response::{IntoResponse, Response},
};
use rmcp::{
    ServerHandler,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService,
        session::{SessionManager, local::LocalSessionManager},
    },
};
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};
use tokio::sync::Mutex;

const SESSION: &str = "mcp-session-id";

pub fn service(app: &Arc<App>) -> Router<Arc<App>> {
    let proxy = Proxy::new(app.clone());
    let mut config = StreamableHttpServerConfig::default()
        // Only web pages send an origin, and none has any business here.
        .enforce_origin_validation()
        .with_allowed_hosts([&app.addresses.name])
        .with_legacy_session_mode(true)
        .with_max_request_body_bytes(MAX_MESSAGE);
    // It continues a session from there after a restart, or when the app was silent for a while.
    config.session_store = Some(Arc::new(app.store.clone()));
    routes(move || proxy.clone(), config).route_layer(from_fn_with_state(app.clone(), check))
}

fn routes<Handler, S>(
    handler: impl Fn() -> Handler + Send + Sync + 'static,
    config: StreamableHttpServerConfig,
) -> Router<S>
where
    Handler: ServerHandler,
    S: Clone + Send + Sync + 'static,
{
    let sessions = Arc::new(LocalSessionManager::default());
    let turns = Arc::new(Turns {
        sessions: sessions.clone(),
        taken: Mutex::default(),
    });
    let mcp = StreamableHttpService::new(move || Ok(handler()), sessions, config);
    Router::new()
        .route_service("/p/{profile}/mcp", mcp)
        .route_layer(from_fn_with_state(turns, bring_back))
}

/// Lets only one request at a time bring a session back into memory.
struct Turns {
    sessions: Arc<LocalSessionManager>,
    /// By session, for as long as a request has its turn or waits for it.
    taken: Mutex<HashMap<String, Weak<Mutex<()>>>>,
}

impl Turns {
    async fn of(&self, session: &str) -> Arc<Mutex<()>> {
        let mut taken = self.taken.lock().await;
        taken.retain(|_, turn| turn.strong_count() > 0);
        if let Some(turn) = taken.get(session).and_then(Weak::upgrade) {
            return turn;
        }
        let turn = Arc::default();
        taken.insert(session.into(), Arc::downgrade(&turn));
        turn
    }
}

/// The library puts a session in memory a moment before it's ready. A request that comes in between would end it.
async fn bring_back(State(turns): State<Arc<Turns>>, request: Request, next: Next) -> Response {
    let Some(id) = request.headers().get(SESSION) else {
        return next.run(request).await;
    };
    let id = text(id).to_owned();
    let turn = turns.of(&id).await;
    let turn = turn.lock().await;
    // Without the session in memory, this request brings it back, and keeps its turn until it's answered.
    if let Ok(true) = turns.sessions.has_session(&id.into()).await {
        drop(turn);
    }
    next.run(request).await
}

/// Lets a request use a session only if its app opened it. The library doesn't check that.
async fn check(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<Caller>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(id) = request.headers().get(SESSION) {
        return match app.store.use_app_session(text(id), &caller).await {
            Ok(true) => next.run(request).await,
            Ok(false) => (StatusCode::NOT_FOUND, "There's no such session.").into_response(),
            Err(error) => unavailable(&error),
        };
    }
    let response = next.run(request).await;
    // The app doesn't know a new session's ID before it gets this answer.
    if let Some(id) = response.headers().get(SESSION) {
        match app.store.give_app_session(text(id), &caller).await {
            Ok(true) => (),
            Ok(false) => return unavailable(&anyhow::anyhow!("a new session wasn't saved")),
            Err(error) => return unavailable(&error),
        }
    }
    response
}

/// Every ID is plain text. Anything else is none.
fn text(id: &HeaderValue) -> &str {
    id.to_str().unwrap_or_default()
}

/// Deletes what has expired.
pub async fn tidy(app: &App) -> anyhow::Result<()> {
    app.store.delete_expired_app_sessions().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::Body;
    use rmcp::{
        model::InitializeRequestParams,
        transport::streamable_http_server::session::{
            SessionState, SessionStore, SessionStoreError,
        },
    };
    use std::{
        collections::BTreeMap,
        sync::atomic::{AtomicUsize, Ordering::SeqCst},
        thread,
        time::Duration,
    };
    use tokio::{
        task::{JoinSet, block_in_place},
        time::sleep,
    };
    use tower::ServiceExt;

    struct Nothing;
    impl ServerHandler for Nothing {}

    /// Knows every session, as the database does after a restart.
    struct Saved;

    #[async_trait]
    impl SessionStore for Saved {
        async fn load(&self, _: &str) -> Result<Option<SessionState>, SessionStoreError> {
            let state = InitializeRequestParams::default();
            Ok(Some(SessionState::new(state)))
        }

        async fn store(&self, _: &str, _: &SessionState) -> Result<(), SessionStoreError> {
            Ok(())
        }

        async fn delete(&self, _: &str) -> Result<(), SessionStoreError> {
            Ok(())
        }
    }

    /// The library has the session in memory before it asks for its handler, and starts it after that.
    /// The handler takes its time here, so requests arrive before, in between and after.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn many_requests_at_once_can_continue_a_session() {
        let started = Arc::new(AtomicUsize::new(0));
        let count = started.clone();
        let handler = move || {
            count.fetch_add(1, SeqCst);
            block_in_place(|| thread::sleep(Duration::from_millis(100)));
            Nothing
        };
        let mut config = StreamableHttpServerConfig::default().with_legacy_session_mode(true);
        config.session_store = Some(Arc::new(Saved));
        let routes = routes::<_, ()>(handler, config).with_state(());

        let mut running = JoinSet::new();
        for number in 0..40 {
            let routes = routes.clone();
            running.spawn(async move {
                sleep(Duration::from_millis(20 * (number / 4))).await;
                let request = Request::post("/p/any/mcp")
                    .header("host", "localhost")
                    .header("accept", "application/json, text/event-stream")
                    .header("content-type", "application/json")
                    .header("mcp-protocol-version", "2025-11-25")
                    .header(SESSION, "saved")
                    .body(Body::from(format!(
                        r#"{{"jsonrpc":"2.0","id":{number},"method":"tools/list"}}"#
                    )))
                    .unwrap();
                routes.oneshot(request).await.unwrap().status()
            });
        }
        let mut answers = BTreeMap::new();
        for status in running.join_all().await {
            *answers.entry(status.as_u16()).or_insert(0) += 1;
        }
        assert_eq!(answers, BTreeMap::from([(200, 40)]));
        assert_eq!(started.load(SeqCst), 1);
    }
}
