//! Requests to parts of the backend, without starting the program.

mod common;

use axum::{
    Extension, Router,
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode, request},
    middleware::from_fn_with_state,
    routing::post,
};
use backend::{
    access::Access,
    api::{App, password::Password},
    callers::{Caller, Profile, check},
    http,
    settings::{Addresses, Settings},
    store::Store,
    upstream,
};
use common::*;
use secrecy::SecretBox;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tower::ServiceExt;

/// Everything that a request needs, with two profiles that have an app each.
async fn app(database: &Database, address: &str) -> Arc<App> {
    let settings = Settings {
        database_url: database.url().into(),
        key: SecretBox::new(Box::new([7; 32])),
    };
    let store = Store::open(&settings).await.unwrap();
    for (profile, key) in [("a", APP_KEY), ("b", OTHER_APP_KEY)] {
        store.add_profile(profile, &[], &key.into()).await.unwrap();
    }
    let addresses = Addresses::new(address, 8001).unwrap();
    Arc::new(App {
        client: upstream::client().unwrap(),
        access: Access::new(&store, &addresses).unwrap(),
        password: Password::start(&store).await.unwrap(),
        addresses,
        store,
    })
}

/// A request with an app's key, to this address of the profile.
fn request(url: String, key: &str) -> request::Builder {
    Request::post(url).header("authorization", format!("Bearer {key}"))
}

#[tokio::test]
async fn each_request_says_who_it_is_from() {
    let database = empty_database().await;
    let app = app(&database, "http://localhost:8000").await;
    let answer = async |Extension(Profile(profile)): Extension<Profile>,
                        Extension(Caller(caller)): Extension<Caller>| {
        format!("{caller} on {profile}")
    };
    let router = Router::new()
        .route("/{profile}", post(answer))
        .route_layer(from_fn_with_state(app.clone(), check))
        .with_state(app);

    for (profile, key) in [("a", APP_KEY), ("b", OTHER_APP_KEY)] {
        let request = request(format!("/{profile}"), key).body(Body::empty());
        let answer = router.clone().oneshot(request.unwrap()).await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        let body = to_bytes(answer.into_body(), 1000).await.unwrap();
        let hash = Bytes::copy_from_slice(&Sha256::digest(key));
        let expected = format!("key-{:x} on {profile}", hash);
        assert_eq!(body, expected);
    }
}

#[tokio::test]
async fn another_public_name_than_localhost_works() {
    let database = empty_database().await;
    let app = app(&database, "https://machine.example").await;
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": { "name": "test", "version": "1.0.0" },
    } });
    for (name, expected) in [("machine.example", 200), ("localhost", 403)] {
        let request = request("/p/a/mcp".to_owned(), APP_KEY)
            .header("host", name)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .body(Body::from(hello.to_string()));
        let answer = http::router(app.clone()).oneshot(request.unwrap());
        assert_eq!(answer.await.unwrap().status(), expected, "{name}");
    }
}
