use crate::common;

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, phc::PasswordHash},
};
use axum::{
    Extension, Router,
    body::{Body, Bytes, to_bytes},
    http::{Request, StatusCode, request},
    middleware::from_fn_with_state,
    routing::post,
};
use backend::{
    api::{self, App, password::Password},
    callers::{Caller, Profile, check},
    calls::Calls,
    http,
    settings::{Addresses, Settings},
    signin::flow::SignIns,
    store::Store,
    tools::ToolLists,
    upstream::{Clients, KeptConnections},
};
use common::*;
use secrecy::SecretBox;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Instant};
use tower::ServiceExt;

async fn app_with_profiles_a_and_b(database: &Database, address: &str) -> Arc<App> {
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
        clients: Clients::new(None).unwrap(),
        password: Password::start(&store).await.unwrap(),
        calls: Calls::start(store.clone()).await.unwrap(),
        addresses,
        store,
        lists: ToolLists::default(),
        sign_ins: SignIns::default(),
        access: backend::signin::access::ServerAccess::default(),
        kept: KeptConnections::default(),
    })
}

fn request_with_key(url: String, key: &str) -> request::Builder {
    Request::post(url).header("authorization", format!("Bearer {key}"))
}

#[tokio::test]
async fn each_request_says_who_it_is_from() {
    let database = empty_database().await;
    let app = app_with_profiles_a_and_b(&database, "http://localhost:8000").await;
    let answer = async |Extension(Profile(profile)): Extension<Profile>,
                        Extension(Caller(caller)): Extension<Caller>| {
        format!("{caller} on {profile}")
    };
    let router = Router::new()
        .route("/{profile}", post(answer))
        .route_layer(from_fn_with_state(app.clone(), check))
        .with_state(app);

    for (profile, key) in [("a", APP_KEY), ("b", OTHER_APP_KEY)] {
        let request = request_with_key(format!("/{profile}"), key).body(Body::empty());
        let answer = router.clone().oneshot(request.unwrap()).await.unwrap();
        assert_eq!(answer.status(), StatusCode::OK);
        let body = to_bytes(answer.into_body(), 1000).await.unwrap();
        let hash = Bytes::copy_from_slice(&Sha256::digest(key));
        let expected = format!("key-{:x} on {profile}", hash);
        assert_eq!(body, expected);
    }
}

#[tokio::test]
async fn a_wrong_code_costs_no_hashing() {
    let database = empty_database().await;
    let app = app_with_profiles_a_and_b(&database, "http://localhost:8000").await;
    let body = json!({ "code": "a wrong code", "password": PASSWORD }).to_string();
    let mut refusals = Vec::new();
    let mut hashings = Vec::new();
    for _ in 0..10 {
        let request = Request::post("/api/password")
            .header("host", &app.addresses.name)
            .header("origin", &app.addresses.dashboard)
            .header("content-type", "application/json")
            .body(Body::from(body.clone()));
        let router = api::router(app.clone());
        let started = Instant::now();
        let answer = router.oneshot(request.unwrap()).await.unwrap();
        refusals.push(started.elapsed());
        assert_eq!(answer.status(), StatusCode::FORBIDDEN);

        let started = Instant::now();
        let hashed: Result<PasswordHash, _> = Argon2::default().hash_password(PASSWORD.as_bytes());
        hashings.push(started.elapsed());
        assert!(hashed.is_ok());
    }
    let refusal = refusals.into_iter().min().unwrap();
    let hashing = hashings.into_iter().min().unwrap();
    assert!(refusal < hashing / 2, "{refusal:?} and {hashing:?}");
}

#[tokio::test]
async fn another_public_name_than_localhost_works() {
    let database = empty_database().await;
    let app = app_with_profiles_a_and_b(&database, "https://machine.example").await;
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-11-25",
        "capabilities": {},
        "clientInfo": { "name": "test", "version": "1.0.0" },
    } });
    for (name, expected) in [("machine.example", 200), ("localhost", 403)] {
        let request = request_with_key("/p/a/mcp".to_owned(), APP_KEY)
            .header("host", name)
            .header("accept", "application/json, text/event-stream")
            .header("content-type", "application/json")
            .body(Body::from(hello.to_string()));
        let answer = http::router(app.clone()).oneshot(request.unwrap());
        assert_eq!(answer.await.unwrap().status(), expected, "{name}");

        let state = Request::get("/api/state").header("host", name);
        let answer = api::router(app.clone()).oneshot(state.body(Body::empty()).unwrap());
        assert_eq!(answer.await.unwrap().status(), expected, "{name}");
    }
}
