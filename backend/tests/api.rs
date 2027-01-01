use crate::common;

use axum::{body::to_bytes, response::IntoResponse};
use backend::api::Problem;
use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use std::{collections::HashSet, process::Command};

fn requests() -> [(&'static str, &'static str, Value); 21] {
    let password = "made-up-key-password";
    [
        ("GET", "/api/state", Value::Null),
        (
            "POST",
            "/api/password",
            json!({ "code": "a", "password": password }),
        ),
        ("POST", "/api/session", json!({ "password": password })),
        ("DELETE", "/api/session", Value::Null),
        ("GET", "/api/profiles", Value::Null),
        (
            "POST",
            "/api/profiles",
            json!({ "name": "a", "logins": [] }),
        ),
        (
            "POST",
            "/api/servers",
            json!({ "url": "http://machine.example/mcp", "name": "a", "profile": "a" }),
        ),
        ("PUT", "/api/profiles/{id}/logins", json!({ "logins": [1] })),
        (
            "PUT",
            "/api/profiles/{id}/logins/{login}/tools",
            json!({ "on": ["a"], "off": [] }),
        ),
        ("GET", "/api/logins", Value::Null),
        (
            "POST",
            "/api/logins",
            json!({ "url": "http://machine.example/mcp", "name": "a", "note": "", "profiles": [] }),
        ),
        (
            "POST",
            "/api/logins/check",
            json!({ "url": "http://machine.example/mcp" }),
        ),
        ("PATCH", "/api/logins/{id}", json!({ "note": "a" })),
        ("DELETE", "/api/logins/{id}", Value::Null),
        (
            "POST",
            "/api/sign-ins",
            json!({ "url": "http://machine.example/mcp", "name": "a", "note": "", "profiles": [] }),
        ),
        ("POST", "/api/logins/{id}/sign-in", json!({})),
        ("POST", "/api/sign-ins/finish", json!({ "query": "a=b" })),
        ("POST", "/api/sign-ins/{id}/keep", Value::Null),
        ("DELETE", "/api/apps/{id}", Value::Null),
        ("GET", "/api/approval", Value::Null),
        (
            "POST",
            "/api/approval",
            json!({ "query": "a=b", "approve": true }),
        ),
    ]
}

async fn start() -> Proxy {
    Proxy::start_with(&json!({ "logins": [], "profiles": [] })).await
}

#[test]
fn every_request_is_described_once() {
    let print = || {
        let done = Command::new(env!("CARGO_BIN_EXE_openapi"))
            .env_clear()
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
        done.stdout
    };
    let printed = print();
    assert_eq!(print(), printed);
    let description: Value = serde_json::from_slice(&printed).unwrap();

    let mut described = HashSet::new();
    let mut names = HashSet::new();
    for (path, methods) in description["paths"].as_object().unwrap() {
        for (method, operation) in methods.as_object().unwrap() {
            described.insert((method.to_uppercase(), path.clone()));
            let name = operation["operationId"].as_str().unwrap();
            assert!(names.insert(name), "two are called {name}");
        }
    }
    let expected = requests().map(|(method, path, _)| (method.into(), path.into()));
    assert_eq!(described, HashSet::from(expected));
}

#[tokio::test]
async fn only_signing_in_works_without_the_password() {
    let proxy = start().await;
    let for_signing_in = [
        ("GET", "/api/state"),
        ("POST", "/api/password"),
        ("POST", "/api/session"),
    ];
    for (method, path, body) in requests() {
        let works = proxy.api(method, path, &body).await.status != 401;
        let expected = for_signing_in.contains(&(method, path));
        assert_eq!(works, expected, "{method} {path}");
    }
}

#[tokio::test]
async fn changes_from_other_pages_are_refused() {
    let proxy = start().await;
    let own = proxy.dashboard();
    let look_alike = format!("{own}.example");
    let apps = proxy.url().replace(&format!("/p/{PROFILE}/mcp"), "");
    let others = [
        None,
        Some("https://other.example"),
        Some("null"),
        Some(&*look_alike),
        Some(&*apps),
    ];
    for (method, path, body) in requests() {
        if method == "GET" {
            continue;
        }
        let reply = proxy.api(method, path, &body).await;
        let usual = reply.message["error"].as_str().unwrap();
        for origin in others {
            let reply = proxy.api_from(origin, method, path, &body).await;
            assert_eq!(reply.status, 403, "{method} {path} from {origin:?}");
            let error = reply.message["error"].as_str().unwrap();
            assert_ne!(error, usual, "{method} {path} from the dashboard");
        }
    }
}

#[tokio::test]
async fn the_dashboard_only_answers_at_its_own_name() {
    let proxy = Proxy::start_empty().await;
    let own = proxy.dashboard();
    let body = json!({ "password": "made-up-key-password" });
    let ask = async |method: Method, path: &str, host: &str| {
        let request = reqwest::Client::new()
            .request(method, format!("{own}{path}"))
            .header("host", host)
            .header("origin", &own)
            .json(&body);
        let reply = request.send().await.unwrap();
        (reply.status().as_u16(), reply.text().await.unwrap())
    };
    let port = own.rsplit(':').next().unwrap();
    for host in ["localhost", "LOCALHOST"] {
        let host = format!("{host}:{port}");
        assert_eq!(ask(Method::GET, "/api/state", &host).await.0, 200, "{host}");
        let (_, text) = ask(Method::POST, "/api/session", &host).await;
        assert!(!text.contains("at its own address"), "{host}: {text}");
    }
    for host in [
        "127.0.0.1",
        "[::1]",
        "page.example",
        "localhost.page.example",
    ] {
        let host = format!("{host}:{port}");
        for (method, path) in [(Method::GET, "/api/state"), (Method::POST, "/api/session")] {
            let (status, text) = ask(method, path, &host).await;
            assert_eq!(status, 403, "{path} on {host}");
            assert!(
                text.contains("at its own address"),
                "{path} on {host}: {text}"
            );
        }
    }
}

#[tokio::test]
async fn apps_cant_reach_the_dashboards_part() {
    let proxy = start().await;
    let state = proxy
        .url()
        .replace(&format!("/p/{PROFILE}/mcp"), "/api/state");
    let reply = reqwest::get(state).await.unwrap();
    assert_eq!(reply.status(), 404);
    let path = format!("/p/{PROFILE}/mcp");
    for method in ["GET", "POST"] {
        let reply = proxy.api(method, &path, &Value::Null).await;
        assert_eq!(reply.status, 404);
    }
    let on_its_own_port = proxy.api("GET", "/api/state", &Value::Null).await;
    assert!(on_its_own_port.message.is_object(), "{on_its_own_port:?}");
    assert_ne!(on_its_own_port.status, 404);
    let on_its_own_port = proxy.send(None, "tools/list", json!({})).await;
    assert_eq!(on_its_own_port.status, 401);
}

#[tokio::test]
async fn a_wrong_body_is_explained_without_repeating_it() {
    let proxy = start().await;
    let password = "made-up-key-password";
    for wrong in [json!(password), json!({ "password": { password: 1 } })] {
        let reply = proxy.api("POST", "/api/session", &wrong).await;
        assert_eq!(reply.status, 422);
        assert!(reply.message["error"].is_string(), "{reply:?}");
        assert!(!reply.text.contains(MARKERS[0]), "{reply:?}");
    }
}

#[tokio::test]
async fn the_proxys_own_problem_shows_no_details() {
    let problem = Problem::from(anyhow::anyhow!("made-up-key-detail"));
    let answer = problem.into_response();
    assert_eq!(answer.status(), 503);
    let body = to_bytes(answer.into_body(), 1000).await.unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("log says why"), "{error}");
    assert!(!error.contains(MARKERS[0]), "{error}");
}
