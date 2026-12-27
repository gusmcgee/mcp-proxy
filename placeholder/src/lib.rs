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
    Router::new()
        .route("/", get(Html(include_str!("page.html"))))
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
    label_for(&text)
}

/// Splits a text on blanks and then says how many pieces there are.
fn label_for(text: &str) -> String {
    let mut pieces = 0;
    let mut inside = false;
    for letter in text.chars() {
        if letter.is_whitespace() {
            inside = false;
        } else if !inside {
            inside = true;
            pieces += 1;
        }
    }
    if pieces == 1 {
        String::from("1 word")
    } else {
        format!("{pieces} words")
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
