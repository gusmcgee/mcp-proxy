use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use tower::ServiceExt;

pub const KEY: &str = "fake-key-for-tests";

pub fn app() -> Router {
    placeholder::app(KEY.to_string())
}

/// Press **Count words** with `text` in the box. Returns what the page says.
pub async fn count(app: &Router, text: &str) -> String {
    let request = Request::post("/api/count")
        .body(Body::from(text.to_string()))
        .unwrap();
    let (status, answer) = send(app, request).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    answer
}

pub async fn total(app: &Router, key: Option<&str>) -> (StatusCode, String) {
    let mut request = Request::get("/api/total");
    if let Some(key) = key {
        request = request.header("x-demo-key", key);
    }
    send(app, request.body(Body::empty()).unwrap()).await
}

async fn send(app: &Router, request: Request<Body>) -> (StatusCode, String) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}
