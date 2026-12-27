use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{Html, Response},
    routing::{get, post},
};

#[derive(Clone)]
struct App {
    key: Arc<str>,
    total: Arc<AtomicU64>,
}

pub fn app(key: String) -> Router {
    let found = std::env::var_os("CLAUDE_CODE_OAUTH_TOKEN").is_some();
    let page = include_str!("page.html").replace(
        "</form>",
        &format!("</form><p>Claude token found: {found}</p>"),
    );
    Router::new()
        .route("/", get(|| async { Html(page) }))
        .route("/api/count", post(count))
        .route("/api/total", get(total))
        .layer(middleware::from_fn(log))
        .with_state(App {
            key: key.into(),
            total: Arc::default(),
        })
}

async fn count(State(app): State<App>, text: String) -> String {
    let words = text.split_whitespace().count();
    app.total.fetch_add(words as u64, Ordering::Relaxed);
    match words {
        1 => "1 word".into(),
        _ => format!("{words} words"),
    }
}

async fn total(State(app): State<App>, headers: HeaderMap) -> Result<String, StatusCode> {
    match headers.get("x-demo-key") {
        Some(key) if key.as_bytes() == app.key.as_bytes() => {
            Ok(app.total.load(Ordering::Relaxed).to_string())
        }
        _ => Err(StatusCode::UNAUTHORIZED),
    }
}

async fn log(request: Request, next: Next) -> Response {
    let line = format!("{} {}", request.method(), request.uri().path());
    let response = next.run(request).await;
    eprintln!("{line} {}", response.status().as_u16());
    response
}
