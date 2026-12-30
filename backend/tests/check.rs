//! Which servers can be used, and what someone hears about the others.

mod common;

use axum::{
    Json, Router,
    body::Body,
    extract::Path,
    http::StatusCode,
    response::{Html, IntoResponse, Redirect, Response},
    routing::post,
};
use backend::{check::usable, upstream};
use common::*;
use futures_util::{future::join_all, stream};
use serde_json::{Value, json};
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use tokio::net::TcpListener;

/// Listens at every address of this machine and closes each connection at once.
struct Trap {
    port: u16,
    connections: Arc<AtomicUsize>,
}

impl Trap {
    async fn set() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::<AtomicUsize>::default();
        let seen = connections.clone();
        tokio::spawn(async move {
            while listener.accept().await.is_ok() {
                seen.fetch_add(1, SeqCst);
            }
        });
        Self { port, connections }
    }

    fn sprung(&self) -> usize {
        self.connections.load(SeqCst)
    }
}

/// Why this URL can't be used.
async fn reason(client: &reqwest::Client, url: &str) -> String {
    match usable(client, url).await {
        Ok(_) => panic!("{url} can be used"),
        Err(reason) => reason,
    }
}

#[tokio::test]
async fn localhost_is_refused_in_every_form() {
    let trap = Trap::set().await;
    let client = upstream::client().unwrap();
    let mut hosts: Vec<_> = ["localhost", "LOCALHOST", "notes.localhost", "localhost."]
        .into_iter()
        .chain(["127.0.0.1", "127.8.9.1", "2130706433", "0x7f.1", "0.0.0.0"])
        .chain(["[::1]", "[::]", "[::ffff:127.0.0.1]", "[::ffff:0.0.0.0]"])
        .map(str::to_owned)
        .collect();
    let mut random = random();
    for _ in 0..50 {
        let number = random.u32(0x7f00_0000..=0x7fff_ffff);
        let [a, b, c, d] = number.to_be_bytes();
        hosts.push(format!("{a}.{b}.{c}.{d}"));
        hosts.push(number.to_string());
        hosts.push(format!("[::ffff:{a:x}{b:02x}:{c:x}{d:02x}]"));
    }
    for host in hosts {
        let url = format!("http://{host}:{}/mcp", trap.port);
        let reason = reason(&client, &url).await;
        assert!(reason.contains("localhost"), "{url}: {reason}");
    }
    assert_eq!(trap.sprung(), 0);

    // It would have noticed one.
    let url = format!("http://{}:{}/mcp", outside(), trap.port);
    let reason = reason(&client, &url).await;
    assert!(reason.contains("can't be reached"), "{reason}");
    assert_eq!(trap.sprung(), 1);
}

/// A login like that can only come from before, or from a name that led somewhere else then.
#[tokio::test]
async fn a_saved_name_cant_lead_to_localhost_either() {
    let trap = Trap::set().await;
    let login = |host: &str| json!({ "label": "work", "url": format!("http://{host}:{}/mcp", trap.port), "key": key_of("work") });
    let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
    let start = async |host: &str| {
        let setup = json!({ "logins": [login(host)], "profiles": [profile] });
        Proxy::start_with(&setup).await
    };
    let call = Call::new("work", "send", "hello");
    let proxy = start("localhost").await;
    assert_eq!(proxy.tools().await, [""; 0]);
    let reply = proxy.call(&call).await;
    assert!(reply.text.contains("can't be reached"), "{reply:?}");
    assert_eq!(trap.sprung(), 0);

    // It would have noticed one.
    let proxy = start(&outside().to_string()).await;
    proxy.call(&call).await;
    assert_ne!(trap.sprung(), 0);
}

/// A server that answers in the way that the path says.
async fn odd_server() -> String {
    let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = Router::new().route("/{*how}", post(answer));
    tokio::spawn(async { axum::serve(listener, router).await });
    format!("http://{}:{port}", outside())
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
    // It ends properly, but the answer never came.
    let end = ([("content-type", "text/event-stream")], Body::empty()).into_response();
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
        "404" => StatusCode::NOT_FOUND.into_response(),
        "503" => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        "html" => Html("<h1>Welcome</h1>").into_response(),
        "half" => half("application/json"),
        "half/stream" => half("text/event-stream"),
        "end/stream" => end,
        "silence" => std::future::pending().await,
        // Only the first message says what kind of server it is.
        "tools/401" if !discovers => StatusCode::UNAUTHORIZED.into_response(),
        "tools/half" if !discovers => half("application/json"),
        "tools/half/stream" if !discovers => half("text/event-stream"),
        "tools/end/stream" if !discovers => end,
        "tools/silence" if !discovers => std::future::pending().await,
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
    let client = upstream::client().unwrap();
    let at = |how: &str| format!("{server}/{how}");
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
        (at(&to_localhost), "leads to another one"),
        (at(&elsewhere), "leads to another one"),
        (at("503"), "can't be reached"),
        (at("half"), "can't be reached"),
        (at("half/stream"), "can't be reached"),
        (at("end/stream"), "can't be reached"),
        (at("silence"), "can't be reached"),
        (at("tools/half"), "can't be reached"),
        (at("tools/half/stream"), "can't be reached"),
        (at("tools/end/stream"), "can't be reached"),
        (at("tools/silence"), "can't be reached"),
        (format!("http://{}:1/mcp", outside()), "can't be reached"),
        ("http://nowhere.invalid/mcp".into(), "can't be reached"),
        ("notes".into(), "isn't a web address"),
        ("notes.example/mcp".into(), "isn't a web address"),
        ("notes.example:80/mcp".into(), "isn't a web address"),
        ("ftp://notes.example/mcp".into(), "isn't a web address"),
        (String::new(), "isn't a web address"),
        (
            server.replace("//", "//me:made-up-key-a@") + "/404",
            "needs a sign-in",
        ),
    ];
    let started = Instant::now();
    let reasons = join_all(cases.iter().map(|(url, _)| reason(&client, url))).await;
    assert!(started.elapsed() < Duration::from_secs(11));
    for ((url, expected), reason) in cases.iter().zip(reasons) {
        assert!(reason.contains(expected), "{url}: {reason}");
        assert!(reason.ends_with('.'), "{url}: {reason}");
        assert!(!reason.contains(MARKERS[0]), "{url}: {reason}");
    }
    assert_eq!(trap.sprung(), 0);
}

/// The server took so long to list its tools that the app heard "didn't work", as if it had to sign in again.
#[tokio::test]
async fn a_server_that_stalls_cant_be_reached() {
    let server = odd_server().await;
    let logins = [("work", "silence"), ("home", "tools/silence")].map(|(label, how)| {
        json!({ "label": label, "url": format!("{server}/{how}"), "key": key_of(label) })
    });
    let profile = json!({ "id": PROFILE, "logins": ["work", "home"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    let reply = proxy.call(&Call::new("work", "send", "hello")).await;
    for login in ["work", "home"] {
        let expected = format!("The server of the login {login:?} can't be reached.");
        let message = reply.message["error"]["message"].as_str().unwrap();
        assert!(message.contains(&expected), "{message}");
    }
}

#[tokio::test]
async fn a_server_that_can_be_used_shows_its_tools() {
    let server = TestServer::open().await;
    let client = upstream::client().unwrap();
    let url = format!(" {}#part", server.url());
    let found = usable(&client, &url)
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    let mut tools: Vec<_> = found
        .tools
        .into_iter()
        .map(|tool| (tool.name, tool.wants_headers))
        .collect();
    tools.sort();
    assert_eq!(found.url.as_str(), server.url());
    let expected = ["delete", "delete_all", "search", "send", "visit"];
    assert_eq!(tools, expected.map(|tool| (tool.to_owned(), false)));
}

#[tokio::test]
async fn it_notices_which_tools_want_headers() {
    let server = TestServer::routing().await;
    let client = upstream::client().unwrap();
    let found = usable(&client, &server.url())
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    let mut tools: Vec<_> = found
        .tools
        .into_iter()
        .map(|tool| (tool.name, tool.wants_headers))
        .collect();
    tools.sort();
    let expected = [("route", true), ("search", false), ("send", false)];
    assert_eq!(
        tools,
        expected.map(|(tool, wants)| (tool.to_owned(), wants))
    );
}
