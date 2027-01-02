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
    transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService},
};
use std::sync::Arc;

mod questions;
use questions::Sessions;

const SESSION: &str = "mcp-session-id";

pub fn service(app: &Arc<App>) -> Router<Arc<App>> {
    let proxy = Proxy::new(app.clone());
    let mut config = config_without_store(&app.addresses.name);
    config.session_store = Some(Arc::new(app.store.clone()));
    routes(move || proxy.clone(), config)
        .route_layer(from_fn_with_state(app.clone(), only_own_sessions))
}

fn config_without_store(own_host: &str) -> StreamableHttpServerConfig {
    StreamableHttpServerConfig::default()
        .enforce_origin_validation()
        .with_allowed_hosts([own_host])
        .with_legacy_session_mode(true)
        .with_max_request_body_bytes(MAX_MESSAGE)
}

fn routes<Handler, S>(
    handler: impl Fn() -> Handler + Send + Sync + 'static,
    config: StreamableHttpServerConfig,
) -> Router<S>
where
    Handler: ServerHandler,
    S: Clone + Send + Sync + 'static,
{
    let sessions = Arc::new(Sessions::new());
    let mcp = StreamableHttpService::new(move || Ok(handler()), sessions, config);
    Router::new().route_service("/p/{profile}/mcp", mcp)
}

async fn only_own_sessions(
    State(app): State<Arc<App>>,
    Extension(caller): Extension<Caller>,
    request: Request,
    next: Next,
) -> Response {
    if let Some(id) = request.headers().get(SESSION) {
        return match app.store.use_app_session(text_or_empty(id), &caller).await {
            Ok(true) => next.run(request).await,
            Ok(false) => (StatusCode::NOT_FOUND, "There's no such session.").into_response(),
            Err(error) => unavailable(&error),
        };
    }
    let response = next.run(request).await;
    if let Some(new_id) = response.headers().get(SESSION) {
        match app
            .store
            .give_app_session(text_or_empty(new_id), &caller)
            .await
        {
            Ok(true) => (),
            Ok(false) => return unavailable(&anyhow::anyhow!("a new session wasn't saved")),
            Err(error) => return unavailable(&error),
        }
    }
    response
}

fn text_or_empty(id: &HeaderValue) -> &str {
    id.to_str().unwrap_or_default()
}

pub async fn tidy(app: &App) -> anyhow::Result<()> {
    app.store.delete_expired_app_sessions().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use axum::body::{Body, to_bytes};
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

    struct EverySessionSaved;

    #[async_trait]
    impl SessionStore for EverySessionSaved {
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn many_requests_at_once_can_continue_a_session() {
        let started = Arc::new(AtomicUsize::new(0));
        let count = started.clone();
        // rmcp has a restored session in memory before it asks for its handler, so requests can come in between.
        let slow_handler = move || {
            count.fetch_add(1, SeqCst);
            block_in_place(|| thread::sleep(Duration::from_millis(100)));
            Nothing
        };
        let mut config = StreamableHttpServerConfig::default().with_legacy_session_mode(true);
        config.session_store = Some(Arc::new(EverySessionSaved));
        let routes = routes::<_, ()>(slow_handler, config).with_state(());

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

    #[tokio::test]
    async fn numbers_from_before_a_session_ended_never_meet_a_later_call() {
        let mut config = StreamableHttpServerConfig::default().with_legacy_session_mode(true);
        config.session_store = Some(Arc::new(EverySessionSaved));
        let routes = routes::<_, ()>(|| Nothing, config).with_state(());
        let send = async |method: &str, last_event: Option<&str>, body: String| {
            let mut request = Request::builder()
                .method(method)
                .uri("/p/any/mcp")
                .header("host", "localhost")
                .header("accept", "application/json, text/event-stream")
                .header("content-type", "application/json")
                .header("mcp-protocol-version", "2025-11-25")
                .header(SESSION, "saved");
            if let Some(last_event) = last_event {
                request = request.header("last-event-id", last_event);
            }
            let request = request.body(Body::from(body)).unwrap();
            let response = routes.clone().oneshot(request).await.unwrap();
            let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
            String::from_utf8(body.into()).unwrap()
        };
        let list = |id: u8| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/list"}}"#);

        let first = send("POST", None, list(1)).await;
        let number = first.lines().find_map(|line| line.strip_prefix("id: "));
        send("DELETE", None, String::new()).await;
        send("POST", None, list(2)).await;
        let rest = send("GET", number, String::new()).await;
        assert!(
            rest.contains(r#""id":1,"error""#)
                && rest.contains("broke off")
                && !rest.contains(r#""id":2"#),
            "{rest}"
        );
    }

    #[tokio::test]
    async fn rmcp_refuses_web_pages_and_other_hosts_too() {
        let config = config_without_store("own.example");
        let routes = routes::<_, ()>(|| Nothing, config).with_state(());
        let status = async |host: &str, origin: Option<&str>| {
            let mut request = Request::post("/p/any/mcp")
                .header("host", host)
                .header("accept", "application/json, text/event-stream")
                .header("content-type", "application/json");
            if let Some(origin) = origin {
                request = request.header("origin", origin);
            }
            let body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"old","version":"1.0.0"}}}"#;
            let request = request.body(Body::from(body)).unwrap();
            routes.clone().oneshot(request).await.unwrap().status()
        };

        assert_eq!(status("own.example", None).await, 200);
        assert_eq!(status("other.example", None).await, 403);
        for page in ["https://other.example", "https://own.example"] {
            assert_eq!(status("own.example", Some(page)).await, 403, "{page}");
        }
    }
}
