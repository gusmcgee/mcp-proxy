use crate::common;

use backend::settings::Addresses;
use common::*;
use serde_json::json;
use std::{ffi::OsString, os::unix::ffi::OsStringExt, process::Command};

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

    let origin = proxy.url().replace(&format!("/p/{PROFILE}/mcp"), "");
    for (path, usual, for_the_containers_own_check) in
        [("/health", 200, 200), ("/doesnt-exist", 404, 403)]
    {
        for (name, expected) in [
            ("localhost", usual),
            ("LOCALHOST:443", usual),
            ("127.0.0.1", for_the_containers_own_check),
            ("other.example", 403),
        ] {
            let request = reqwest::Client::new().get(origin.clone() + path);
            let reply = request.header("host", name).send().await.unwrap();
            assert_eq!(reply.status(), expected, "{path} on {name}");
        }
    }
}

#[tokio::test]
async fn a_web_page_cant_reach_it_even_under_a_name_of_its_own() {
    let proxy = Proxy::start_with(&json!({ "logins": [], "profiles": [] })).await;
    let own = proxy.url().replace(&format!("/p/{PROFILE}/mcp"), "");
    let ask = async |path: &str, headers: &[(&str, &str)]| {
        let mut request = reqwest::Client::new().get(own.clone() + path);
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.send().await.unwrap().status()
    };
    let sign_in = "/.well-known/oauth-authorization-server";
    for (path, without_a_page) in [("/health", 200), (sign_in, 200), ("/doesnt-exist", 404)] {
        assert_eq!(ask(path, &[]).await, without_a_page, "{path}");
        for from_a_page in [
            &[("origin", "https://page.example")][..],
            &[("origin", "null")],
            &[("origin", &own)],
            &[("host", "page.example")],
            &[("host", "page.example"), ("origin", "http://page.example")],
        ] {
            let status = ask(path, from_a_page).await;
            assert_eq!(status, 403, "{path} with {from_a_page:?}");
        }
    }
}

#[test]
fn a_missing_setting_stops_the_start() {
    let settings = [
        ("LISTEN", "127.0.0.1:0"),
        ("LISTEN_DASHBOARD", "127.0.0.1:0"),
        ("PUBLIC_ADDRESS", "https://machine.example"),
        ("DASHBOARD_PORT", "8443"),
    ];
    for (missing, _) in settings {
        let done = Command::new(env!("CARGO_BIN_EXE_backend"))
            .env_clear()
            .envs(settings.into_iter().filter(|(name, _)| *name != missing))
            .output()
            .unwrap();
        let error = String::from_utf8(done.stderr).unwrap();
        assert!(error.contains(&format!("{missing} isn't set")), "{error}");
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
    for fine in [
        "https://machine.example",
        "https://machine.example:8000",
        "http://localhost:8000",
    ] {
        let only_the_next_setting = "KEY_FILE isn't set";
        let error = start(fine, "8443");
        assert!(error.contains(only_the_next_setting), "{fine}: {error}");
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

#[test]
fn a_setting_that_isnt_text_is_refused_without_repeating_it() {
    let password_in_latin_1 = [MARKERS[0].as_bytes(), b"\xe9"].concat();
    let done = Command::new(env!("CARGO_BIN_EXE_backend"))
        .env_clear()
        .env("LISTEN", OsString::from_vec(password_in_latin_1))
        .output()
        .unwrap();
    let error = String::from_utf8(done.stderr).unwrap();
    assert!(
        error.contains("LISTEN isn't set, or isn't plain text"),
        "{error}"
    );
    assert!(!error.contains(MARKERS[0]), "{error}");
}
