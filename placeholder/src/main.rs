use std::env;

#[tokio::main]
async fn main() {
    let key = env::var("DEMO_KEY").unwrap_or_default();
    assert!(!key.is_empty(), "set DEMO_KEY first");
    let address = env::var("LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(&address).await.unwrap();
    eprintln!("listening on http://{address}");
    axum::serve(listener, placeholder::app(key)).await.unwrap();
}
