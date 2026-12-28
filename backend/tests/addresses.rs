//! Which addresses the backend answers on, and which settings it refuses to start with.

mod common;

use backend::settings::Addresses;
use common::*;
use serde_json::json;
use std::process::Command;

#[tokio::test]
async fn only_the_public_name_is_answered() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let works = proxy.call(&Call::new("work", "send", "hello")).await;
    assert!(works.worked(), "{works:?}");
    let before = server.record().await;

    let key = format!("Bearer {APP_KEY}");
    for name in ["other.example", "localhost.other.example", "127.0.0.1"] {
        let call = json!({ "name": "work__send", "arguments": { "text": "to another name" } });
        let headers = [("authorization", &*key), ("host", name)];
        let reply = proxy.send_with(&headers, "tools/call", call).await;
        assert_eq!(reply.status, 403, "{name}: {reply:?}");
    }
    assert_eq!(server.record().await, before);

    // The check is in front of everything, also of what doesn't exist.
    let origin = proxy.url().replace(&format!("/p/{PROFILE}/mcp"), "");
    for (path, usual, here) in [("/health", 200, 200), ("/anything", 404, 403)] {
        for (header, value, expected) in [
            ("host", "localhost", usual),
            ("host", "LOCALHOST:443", usual),
            // The container's own check knows only this one.
            ("host", "127.0.0.1", here),
            ("host", "other.example", 403),
            ("origin", "https://other.example", 403),
            ("origin", &origin, 403),
        ] {
            let request = reqwest::Client::new().get(origin.clone() + path);
            let reply = request.header(header, value).send().await.unwrap();
            assert_eq!(reply.status(), expected, "{path} with {header}: {value}");
        }
    }
}

#[test]
fn a_wrong_address_stops_the_start() {
    let start = |address: &str, port: &str| {
        let done = Command::new(env!("CARGO_BIN_EXE_backend"))
            .env_clear()
            .env("LISTEN", "127.0.0.1:0")
            .env("LISTEN_DASHBOARD", "127.0.0.1:0")
            .env("PUBLIC_ADDRESS", address)
            .env("DASHBOARD_PORT", port)
            .output()
            .unwrap();
        assert!(!done.status.success());
        String::from_utf8(done.stderr).unwrap()
    };
    for address in [
        "https://machine.example",
        "https://machine.example:8000",
        "http://localhost:8000",
    ] {
        // The next setting is missing, so this one is fine.
        let error = start(address, "8443");
        assert!(error.contains("KEY_FILE isn't set"), "{address}: {error}");
    }
    for address in [
        "",
        "machine.example",
        "https://machine.example/path",
        "https://machine.example?a=b",
        "https://machine.example#a",
        "https://made-up-key-user@machine.example",
        "https://:made-up-key-password@machine.example",
        "ftp://machine.example",
        "http://machine.example",
        "http://localhost.machine.example",
    ] {
        let error = start(address, "8443");
        assert!(
            error.contains("PUBLIC_ADDRESS must be"),
            "{address}: {error}"
        );
        assert!(!error.contains(MARKERS[0]), "{error}");
    }
    for port in ["", "0", "65536", "https"] {
        let error = start("https://machine.example", port);
        assert!(error.contains("DASHBOARD_PORT must be"), "{port}: {error}");
    }
}

#[test]
fn every_address_comes_from_the_public_one() {
    for (public, port, own, dashboard) in [
        (
            "https://machine.example",
            8443,
            "https://machine.example",
            "https://machine.example:8443",
        ),
        (
            "https://Machine.Example:443/",
            8443,
            "https://machine.example",
            "https://machine.example:8443",
        ),
        (
            "https://machine.example:8000",
            443,
            "https://machine.example:8000",
            "https://machine.example",
        ),
        (
            "http://localhost:8000",
            8001,
            "http://localhost:8000",
            "http://localhost:8001",
        ),
    ] {
        let addresses = Addresses::new(public, port).unwrap();
        assert_eq!(addresses.public, own);
        assert_eq!(addresses.dashboard, dashboard);
        assert_eq!(addresses.profile("k3v9"), format!("{own}/p/k3v9/mcp"));
    }
}
