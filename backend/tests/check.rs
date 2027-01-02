use crate::common;

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Request},
    http::{StatusCode, header::USER_AGENT},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::post,
};
use backend::{check, settings::Addresses, store::Credential, upstream::Clients};
use common::*;
use futures_util::{future::join_all, stream};
use rmcp::model::Tool;
use serde_json::{Value, json};
use std::{
    io,
    time::{Duration, Instant},
};
use tokio::net::TcpListener;
use url::Url;

async fn usable(clients: &Clients, url: &str) -> Result<(Url, Vec<Tool>), String> {
    let own = Addresses::new("http://localhost:8801", 8800).unwrap();
    let url = check::address(&own, url)?;
    let (tools, _) = check::tools(clients, &url, &Credential::Open, None).await?;
    Ok((url, tools))
}

async fn reason(clients: &Clients, url: &str) -> String {
    match usable(clients, url).await {
        Ok(_) => panic!("{url} can be used"),
        Err(reason) => reason,
    }
}

const LOCALHOST: [&str; 7] = [
    "localhost",
    "LOCALHOST",
    "127.0.0.1",
    "127.1",
    "2130706433",
    "[::1]",
    "[0:0::1]",
];

fn other_names_of_this_computer() -> Vec<String> {
    let mut hosts: Vec<_> = ["notes.localhost", "localhost.", "127.8.9.1", "0x7f.2"]
        .into_iter()
        .chain(["0.0.0.0", "[::]", "[::ffff:127.0.0.1]", "[::ffff:0.0.0.0]"])
        .map(str::to_owned)
        .collect();
    let mut random = random();
    for _ in 0..50 {
        let number = random.u32(0x7f00_0002..=0x7fff_ffff);
        let [a, b, c, d] = number.to_be_bytes();
        hosts.push(format!("{a}.{b}.{c}.{d}"));
        hosts.push(number.to_string());
        hosts.push(format!("[::ffff:{a:x}{b:02x}:{c:x}{d:02x}]"));
    }
    hosts
}

#[tokio::test]
async fn localhost_is_refused_in_every_form() {
    let trap = Trap::set().await;
    let clients = Clients::new(None).unwrap();
    let hosts = LOCALHOST.map(str::to_owned).into_iter();
    for host in hosts.chain(other_names_of_this_computer()) {
        for scheme in ["http", "https"] {
            let url = format!("{scheme}://{host}:{}/mcp", trap.port);
            let reason = reason(&clients, &url).await;
            assert!(reason.contains("localhost address"), "{url}: {reason}");
        }
    }
    assert_eq!(trap.sprung(), 0);

    let url = format!("http://{}:{}/mcp", outside(), trap.port);
    let reason = reason(&clients, &url).await;
    assert!(reason.contains("can't be reached"), "{reason}");
    assert_ne!(trap.sprung(), 0, "the trap notices nothing");
}

#[tokio::test]
async fn only_plain_localhost_leads_to_this_computer() {
    let forwarder = Forwarder::start().await;
    let clients = Clients::new(Some(forwarder.socket.clone())).unwrap();
    let trap = Trap::set().await;
    for host in other_names_of_this_computer() {
        for scheme in ["http", "https"] {
            let url = format!("{scheme}://{host}:{}/mcp", trap.port);
            let reason = reason(&clients, &url).await;
            assert!(reason.contains("Use localhost instead"), "{url}: {reason}");
        }
    }
    for host in LOCALHOST {
        let url = format!("https://{host}:{}/mcp", trap.port);
        let reason = reason(&clients, &url).await;
        assert!(reason.contains("use http://"), "{url}: {reason}");
    }
    assert_eq!(trap.sprung(), 0);

    let server = odd_server_at("127.0.0.1").await;
    for host in LOCALHOST {
        let url = format!("{}/tools/works", server.replace("127.0.0.1", host));
        let found = usable(&clients, &url).await;
        assert!(found.is_ok(), "{url}: {:?}", found.err());
    }
}

#[tokio::test]
async fn a_server_on_localhost_cant_lead_elsewhere_or_look_as_if_it_was_off() {
    let forwarder = Forwarder::start().await;
    let clients = Clients::new(Some(forwarder.socket.clone())).unwrap();
    let trap = Trap::set().await;
    let server = odd_server_at("127.0.0.1").await;
    for (how, expected) in [
        (
            format!("localhost:{}/mcp", trap.port),
            "leads to another one",
        ),
        (
            format!("{}:{}/mcp", outside(), trap.port),
            "leads to another one",
        ),
        ("503".into(), "answers with an error of its own (503)"),
        ("504".into(), "can't be reached"),
    ] {
        let reason = reason(&clients, &format!("{server}/{how}")).await;
        assert!(reason.contains(expected), "{how}: {reason}");
    }
    assert_eq!(trap.sprung(), 0);
}

#[tokio::test]
async fn a_saved_address_cant_lead_to_this_computer_by_another_name() {
    let trap = Trap::set().await;
    let start = async |hosts: &[&str]| {
        let labels: Vec<_> = (0..hosts.len())
            .map(|number| format!("login{number}"))
            .collect();
        let login = |(label, host)| {
            let url = format!("http://{host}:{}/mcp", trap.port);
            json!({ "label": label, "url": url, "key": key_of("work") })
        };
        let logins: Vec<_> = labels.iter().zip(hosts).map(login).collect();
        let profile = json!({ "id": PROFILE, "logins": labels, "key": APP_KEY });
        Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await
    };
    let call = async |proxy: &Proxy, number: usize| {
        let login = format!("login{number}");
        proxy.call(&Call::new(&login, "send", "hello")).await
    };
    let hosts = [
        "notes.localhost",
        "localhost.",
        "127.8.9.1",
        "0.0.0.0",
        "[::]",
    ];
    let proxy = start(&hosts).await;
    for (number, host) in hosts.iter().enumerate() {
        let reply = call(&proxy, number).await;
        let refused = format!("The server of the login \\\"login{number}\\\" can't be reached.");
        assert!(reply.text.contains(&refused), "{host}: {reply:?}");
    }
    assert_eq!(trap.sprung(), 0);

    let proxy = start(&[&outside().to_string()]).await;
    call(&proxy, 0).await;
    assert_ne!(trap.sprung(), 0, "the trap notices nothing");
}

async fn odd_server() -> String {
    odd_server_at(&outside().to_string()).await
}

async fn odd_server_at(address: &str) -> String {
    serve_at(address, Router::new().route("/{*how}", post(answer))).await
}

async fn serve_at(address: &str, router: Router) -> String {
    let listener = TcpListener::bind((address, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async { axum::serve(listener, router).await });
    format!("http://{address}:{port}")
}

async fn answer(Path(how): Path<String>, Json(message): Json<Value>) -> Response {
    let discovers = message["method"] == "server/discover";
    let half = |kind: &'static str| {
        let parts = [
            Ok(r#"data: {"jsonrpc": "2.0""#),
            Err(io::Error::other("cut off")),
        ];
        let body = Body::from_stream(stream::iter(parts));
        ([("content-type", kind)], body).into_response()
    };
    let ends_without_an_answer =
        ([("content-type", "text/event-stream")], Body::empty()).into_response();
    let challenge = [("www-authenticate", "Bearer")];
    let result = |mut result: Value| {
        result["resultType"] = json!("complete");
        Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })).into_response()
    };
    match &*how {
        "401" => StatusCode::UNAUTHORIZED.into_response(),
        "401/challenge" => (StatusCode::UNAUTHORIZED, challenge).into_response(),
        "403" => StatusCode::FORBIDDEN.into_response(),
        "403/challenge" => (StatusCode::FORBIDDEN, challenge).into_response(),
        "303" => Redirect::to("/404").into_response(),
        "404" => StatusCode::NOT_FOUND.into_response(),
        "502" => StatusCode::BAD_GATEWAY.into_response(),
        "503" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        "504" => StatusCode::GATEWAY_TIMEOUT.into_response(),
        "html" => Html("<h1>Welcome</h1>").into_response(),
        "half" => half("application/json"),
        "half/stream" => half("text/event-stream"),
        "end/stream" => ends_without_an_answer,
        "silence" => std::future::pending().await,
        "tools/401" if !discovers => StatusCode::UNAUTHORIZED.into_response(),
        "tools/half" if !discovers => half("application/json"),
        "tools/half/stream" if !discovers => half("text/event-stream"),
        "tools/end/stream" if !discovers => ends_without_an_answer,
        "tools/silence" if !discovers => std::future::pending().await,
        "tools/works" if !discovers => result(json!({ "tools": [] })),
        "tools/none" if !discovers => {
            let error = json!({ "code": -32601, "message": "made-up-key-detail" });
            Json(json!({ "jsonrpc": "2.0", "id": message["id"], "error": error })).into_response()
        }
        how if how.starts_with("tools/") => result(json!({
            "supportedVersions": ["2026-07-28"],
            "capabilities": { "tools": {} },
            "ttlMs": 0,
            "cacheScope": "private",
        })),
        to => Redirect::temporary(&format!("http://{to}")).into_response(),
    }
}

#[tokio::test]
async fn each_reason_is_named() {
    let trap = Trap::set().await;
    let server = odd_server().await;
    let clients = Clients::new(None).unwrap();
    let at = |how: &str| format!("{server}/{how}");
    let with_login = |login: &str| at("404").replace("//", &format!("//{login}@"));
    let to_localhost = format!("localhost:{}/mcp", trap.port);
    let elsewhere = format!("{}:{}/mcp", outside(), trap.port);
    let cases = [
        (at("401"), "needs a sign-in"),
        (at("401/challenge"), "needs a sign-in"),
        (at("tools/401"), "needs a sign-in"),
        (at("403"), "needs a sign-in"),
        (at("403/challenge"), "needs a sign-in"),
        (at("404"), "isn't an MCP server"),
        (at("html"), "isn't an MCP server"),
        (at("tools/none"), "isn't an MCP server"),
        (at("303"), "leads to another one"),
        (at(&to_localhost), "leads to another one"),
        (at(&elsewhere), "leads to another one"),
        (at("502"), "answers with an error of its own (502)"),
        (at("503"), "answers with an error of its own (503)"),
        (at("half"), "can't be reached"),
        (at("half/stream"), "can't be reached"),
        (at("end/stream"), "can't be reached"),
        (at("silence"), "didn't answer within 10 seconds"),
        (at("tools/half"), "can't be reached"),
        (at("tools/half/stream"), "can't be reached"),
        (at("tools/end/stream"), "can't be reached"),
        (at("tools/silence"), "didn't answer within 10 seconds"),
        (format!("http://{}:1/mcp", outside()), "can't be reached"),
        ("http://nowhere.invalid/mcp".into(), "can't be reached"),
        ("notes".into(), "isn't a web address"),
        ("notes.example/mcp".into(), "isn't a web address"),
        ("notes.example:80/mcp".into(), "isn't a web address"),
        ("ftp://notes.example/mcp".into(), "isn't a web address"),
        (String::new(), "isn't a web address"),
        (with_login("me:made-up-key-a"), "in front of an @"),
        (with_login("made-up-key-a"), "in front of an @"),
        (with_login(":made-up-key-a"), "in front of an @"),
    ];
    let started = Instant::now();
    let reasons = join_all(cases.iter().map(|(url, _)| reason(&clients, url))).await;
    assert!(started.elapsed() < Duration::from_secs(11));
    for ((url, expected), reason) in cases.iter().zip(reasons) {
        assert!(reason.contains(expected), "{url}: {reason}");
        assert!(reason.ends_with('.'), "{url}: {reason}");
        assert!(!reason.contains(MARKERS[0]), "{url}: {reason}");
    }
    assert_eq!(trap.sprung(), 0);
}

#[test]
fn the_proxys_own_addresses_are_refused() {
    let at_home = Addresses::new("http://localhost:8801", 8800).unwrap();
    let elsewhere = Addresses::new("https://machine.example", 8443).unwrap();
    for (own, url) in [
        (&at_home, "http://localhost:8800/"),
        (&at_home, "http://LOCALHOST:8801/p/a/mcp"),
        (&at_home, "http://127.0.0.1:8801/mcp"),
        (&at_home, "http://[::1]:8800/mcp?a=b"),
        (&elsewhere, "https://machine.example/p/a/mcp"),
        (&elsewhere, "https://machine.example:443/mcp"),
        (&elsewhere, "https://machine.example:8443/mcp"),
    ] {
        let refused = check::address(own, url).unwrap_err();
        assert!(refused.contains("the proxy itself"), "{url}: {refused}");
    }
    for (own, url) in [
        (&at_home, "http://localhost:8802/mcp"),
        (&at_home, "http://machine.example:8801/mcp"),
        (&elsewhere, "http://localhost:8443/mcp"),
        (&elsewhere, "https://machine.example:8444/mcp"),
        (&elsewhere, "https://other.example/mcp"),
    ] {
        assert_eq!(check::address(own, url).unwrap().as_str(), url);
    }
}

#[tokio::test]
async fn a_server_that_stalls_cant_be_reached() {
    let server = odd_server().await;
    let logins = [("work", "silence"), ("home", "tools/silence")].map(|(label, how)| {
        json!({ "label": label, "url": format!("{server}/{how}"), "key": key_of(label) })
    });
    let profile = json!({ "id": PROFILE, "logins": ["work", "home"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    for login in ["work", "home"] {
        let reply = proxy.call(&Call::new(login, "send", "hello")).await;
        let expected = format!("The server of the login {login:?} can't be reached.");
        let message = reply.message["error"]["message"].as_str().unwrap();
        assert!(message.contains(&expected), "{message}");
        assert!(!message.contains("key"), "{message}");
        assert!(proxy.holds(&format!(
            "exists (select from logins where label = '{login}' and problem = 'no_answer')"
        )));
    }
}

#[tokio::test]
async fn a_server_that_can_be_used_shows_its_tools() {
    let server = TestServer::open().await;
    let clients = Clients::new(None).unwrap();
    let url = format!(" {}#part", server.url());
    let (shown, tools) = usable(&clients, &url)
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    let mut tools: Vec<_> = tools.into_iter().map(|tool| tool.name).collect();
    tools.sort();
    assert_eq!(shown.as_str(), server.url());
    let expected = ["delete", "delete_all", "search", "send", "visit"];
    assert_eq!(tools, expected);
}

#[tokio::test]
async fn a_server_that_turns_away_programs_without_a_name_can_be_used() {
    let forwarder = Forwarder::start().await;
    let clients = Clients::new(Some(forwarder.socket.clone())).unwrap();
    let strict = middleware::from_fn(async |request: Request, next: Next| {
        if request.headers().contains_key(USER_AGENT) {
            next.run(request).await
        } else {
            StatusCode::FORBIDDEN.into_response()
        }
    });
    let router = Router::new().route("/{*how}", post(answer)).layer(strict);
    for address in ["127.0.0.1", &outside().to_string()] {
        let server = serve_at(address, router.clone()).await;
        let found = usable(&clients, &format!("{server}/tools/works")).await;
        assert!(found.is_ok(), "{address}: {:?}", found.err());
    }
}

#[tokio::test]
async fn an_address_that_no_server_should_have_is_named() {
    let clients = Clients::new(None).unwrap();
    for url in ["http://169.254.169.254/mcp", "https://[fe80::1]:8000/mcp"] {
        let reason = reason(&clients, url).await;
        assert_eq!(
            reason,
            "This address is one that no server should have, such as 169.254.1.1, so nothing was sent to it. \
             Use another address of the server, or localhost if it runs on this computer."
        );
    }

    let login =
        json!({ "label": "work", "url": "http://169.254.169.254/mcp", "key": key_of("work") });
    let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    let reply = proxy.call(&Call::new("work", "send", "hello")).await;
    let expected = format!(
        "The server of the login \"work\" can't be reached. Its address is one that no server should have, \
         such as 169.254.1.1, so nothing was sent to it. Add it again by another address in the dashboard, at {}/logins.",
        proxy.dashboard()
    );
    let message = reply.message["error"]["message"].as_str().unwrap();
    assert!(message.contains(&expected), "{message}");
}
