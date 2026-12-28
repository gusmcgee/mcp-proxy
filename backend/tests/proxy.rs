//! Calls through the running proxy when something is down, broken, huge or not allowed.

mod common;

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::post,
};
use common::*;
use serde_json::{Value, json};
use std::{
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, task::JoinSet};

/// Input for `seed`: one profile, with logins at these addresses that hold their own account's key.
fn setup(logins: &[(&str, &str)]) -> Value {
    let labels: Vec<_> = logins.iter().map(|(label, _)| label).collect();
    let logins: Vec<_> = logins
        .iter()
        .map(|(label, url)| json!({ "label": label, "url": url, "key": key_of(label) }))
        .collect();
    json!({ "logins": logins, "profiles": [{ "id": PROFILE, "logins": labels, "key": APP_KEY }] })
}

fn error(reply: &Reply) -> &str {
    let message = reply.message["error"]["message"].as_str();
    message.unwrap_or_else(|| panic!("no error: {reply:?}"))
}

/// Repeats a call until it's answered with this status, for at most 10 seconds.
async fn answered_with(proxy: &Proxy, status: u16) -> Reply {
    let start = Instant::now();
    loop {
        let reply = proxy.call(&Call::new("work", "send", "again")).await;
        assert!(start.elapsed() < Duration::from_secs(10), "{reply:?}");
        if reply.status == status {
            return reply;
        }
    }
}

#[tokio::test]
async fn a_dead_server_only_loses_its_own_tools() {
    let server = TestServer::start(&["work"]).await;
    let dying = TestServer::start(&["home"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url()), ("home", &dying.url())])).await;
    let mut tools = proxy.tools().await;
    tools.sort();
    assert_eq!(
        tools,
        ["home__search", "home__send", "work__search", "work__send"]
    );
    drop(dying);
    // Nothing ever listened here. The address holds a key, as some do.
    let nowhere = format!("http://127.0.0.1:1/mcp?key={}", key_of("home"));
    let never = Proxy::start_with(&setup(&[("work", &server.url()), ("home", &nowhere)])).await;

    for proxy in [proxy, never] {
        let mut tools = proxy.tools().await;
        tools.sort();
        assert_eq!(tools, ["work__search", "work__send"]);
        let works = proxy.call(&Call::new("work", "send", "hello")).await;
        assert!(works.worked(), "{works:?}");

        let failed = proxy.call(&Call::new("home", "send", "hello")).await;
        let message = error(&failed);
        assert!(
            message.contains("home") && message.contains("can't be reached"),
            "{message}"
        );
        let logs = proxy.logs();
        assert!(logs.contains("\"home\" can't be reached"), "{logs}");
        for text in [&failed.text, &logs] {
            assert!(!text.contains(MARKERS[0]), "{text}");
        }
    }
}

#[tokio::test]
async fn the_database_can_restart() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    let works = proxy.call(&Call::new("work", "send", "before")).await;
    assert!(works.worked(), "{works:?}");
    assert!(proxy.healthy());

    proxy.stop_database();
    // Not 401, because an app would take that as "sign in again".
    answered_with(&proxy, 503).await;
    assert!(!proxy.healthy());

    proxy.start_database().await;
    let works = answered_with(&proxy, 200).await;
    assert!(works.worked(), "{works:?}");
    assert!(proxy.healthy());
}

#[tokio::test]
async fn a_large_message_arrives_unchanged() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    let text = "é\"34567".repeat(1_250_000);

    let reply = proxy.call(&Call::new("work", "send", &text)).await;

    // Printing it would help nobody.
    let answer = &reply.message["result"]["content"][0]["text"];
    assert!(*answer == format!("work sent {text}"), "{}", reply.status);
    let calls = server.calls().await;
    assert_eq!(calls.len(), 1);
    assert!(calls[0].text.as_ref() == Some(&text));
}

#[tokio::test]
async fn the_servers_own_errors_pass_through() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    proxy.tools().await;
    // As if the server had dropped this tool since.
    proxy.sql("insert into tools select id, 'gone' from logins where label = 'work'");
    let key = format!("Bearer {APP_KEY}");
    let call = async |name: &str| {
        let parameters = json!({ "name": name, "arguments": {} });
        proxy.send(Some(&key), "tools/call", parameters).await
    };

    let gone = call("work__gone").await;
    assert_eq!(gone.message["error"]["code"], -32602, "{gone:?}");
    // The server's own words. It doesn't know our name for the tool.
    let message = error(&gone);
    assert!(
        message.contains("gone") && !message.contains("work"),
        "{message}"
    );

    let incomplete = call("work__send").await;
    assert_eq!(
        incomplete.message["result"]["isError"], true,
        "{incomplete:?}"
    );

    let unknown = call("work__nope").await;
    assert_eq!(unknown.message["error"]["code"], -32602, "{unknown:?}");
    assert!(error(&unknown).contains("work__nope"), "{unknown:?}");

    let calls = server.calls().await;
    let tools: Vec<_> = calls.iter().map(|call| call.tool.as_deref()).collect();
    assert_eq!(tools, [Some("gone"), Some("send")]);
}

#[tokio::test]
async fn web_pages_are_refused() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    let works = proxy.call(&Call::new("work", "send", "from an app")).await;
    assert!(works.worked(), "{works:?}");
    let before = server.record().await;

    let key = format!("Bearer {APP_KEY}");
    for header in [("origin", "https://example.com"), ("host", "example.com")] {
        let call = json!({ "name": "work__send", "arguments": { "text": "from a page" } });
        let headers = [("authorization", &*key), header];
        let reply = proxy.send_with(&headers, "tools/call", call).await;
        assert_eq!(reply.status, 403, "{header:?}: {reply:?}");
    }

    assert_eq!(server.record().await, before);
}

#[tokio::test]
async fn an_app_sees_whose_proxy_it_is() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;

    let key = format!("Bearer {APP_KEY}");
    let reply = proxy.send(Some(&key), "server/discover", json!({})).await;

    let result = &reply.message["result"];
    let info = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
    assert_eq!(info["name"], "mcp-proxy", "{reply:?}");
    assert_eq!(result["capabilities"], json!({ "tools": {} }), "{reply:?}");
}

#[tokio::test]
async fn a_name_that_two_logins_share_is_left_out() {
    let server = TestServer::start(&["a_"]).await;
    let dying = TestServer::start(&["a"]).await;
    let proxy = Proxy::start_with(&setup(&[("a_", &server.url()), ("a", &dying.url())])).await;
    assert_eq!(proxy.tools().await.len(), 4);
    let works = proxy.call(&Call::new("a_", "send", "to a_ alone")).await;
    assert!(works.worked(), "{works:?}");

    // `a_` with `send` and `a` with `_send` are the same name. The list of a dead server stays as it was.
    drop(dying);
    proxy.sql("insert into tools select id, '_send' from logins where label = 'a'");

    assert_eq!(proxy.tools().await, ["a___search"]);
    let before = server.record().await;
    let refused = proxy.call(&Call::new("a_", "send", "to whom?")).await;
    assert_eq!(refused.message["error"]["code"], -32602, "{refused:?}");
    assert_eq!(server.record().await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn first_calls_read_each_list_once() {
    let server = TestServer::start(&["work", "home"]).await;
    let logins = [("work", &*server.url()), ("home", &*server.url())];
    let proxy = Arc::new(Proxy::start_with(&setup(&logins)).await);

    let mut running = JoinSet::new();
    for number in 0..100 {
        let proxy = proxy.clone();
        let login = if number % 2 == 0 { "work" } else { "home" };
        let call = Call::new(login, "send", &number.to_string());
        running.spawn(async move { proxy.call(&call).await });
    }
    for reply in running.join_all().await {
        assert!(reply.worked(), "{reply:?}");
    }

    let record = server.record().await;
    for login in ["work", "home"] {
        let lists = record.iter().filter(|request| {
            request.account.as_deref() == Some(login)
                && request.method.as_deref() == Some("tools/list")
        });
        assert_eq!(lists.count(), 1, "{login}");
    }
}

/// A server that has odd tools, and does to each call what the call's text says.
struct OddServer {
    url: String,
    /// The text of each call.
    calls: Arc<Mutex<Vec<Value>>>,
}

impl OddServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let calls = Arc::default();
        let server = Router::new()
            .route("/mcp", post(Self::answer))
            .with_state(Arc::clone(&calls));
        tokio::spawn(async { axum::serve(listener, server).await });
        Self { url, calls }
    }

    async fn answer(State(calls): State<Arc<Mutex<Vec<Value>>>>, body: String) -> Response {
        let message: Value = serde_json::from_str(&body).unwrap();
        let events = [("content-type", "text/event-stream")];
        let mut result = match message["method"].as_str() {
            Some("server/discover") => json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            Some("tools/list") => {
                let names = ["send", "send", "zero\0"];
                let tools =
                    names.map(|name| json!({ "name": name, "inputSchema": { "type": "object" } }));
                json!({ "tools": tools })
            }
            _ => {
                let text = message["params"]["arguments"]["text"].clone();
                calls.lock().unwrap().push(text.clone());
                match text.as_str().unwrap() {
                    "end without an answer" => return (events, Body::empty()).into_response(),
                    "cut the connection" => {
                        let cut = Err::<String, _>(io::Error::other("cut off"));
                        let body = Body::from_stream(futures_util::stream::iter([cut]));
                        return (events, body).into_response();
                    }
                    "ask for a sign-in" => {
                        return (StatusCode::UNAUTHORIZED, [("www-authenticate", "Bearer")])
                            .into_response();
                    }
                    "ask for approval" => json!({
                        "resultType": "input_required",
                        "requestState": "waiting",
                    }),
                    other => panic!("nobody taught it to {other}"),
                }
            }
        };
        let kind = result["resultType"].as_str().unwrap_or("complete");
        result["resultType"] = json!(kind);
        Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })).into_response()
    }
}

#[tokio::test]
async fn a_failed_call_is_explained_and_not_repeated() {
    let server = OddServer::start().await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url)])).await;
    let unknown =
        "The login \"work\" didn't answer, so it isn't known whether the call went through.";
    let failed = "The login \"work\" didn't work.";
    let cases = [
        ("end without an answer", unknown),
        ("cut the connection", unknown),
        ("ask for a sign-in", failed),
        ("ask for approval", failed),
    ];

    for (text, expected) in cases {
        let reply = proxy.call(&Call::new("work", "send", text)).await;
        assert_eq!(error(&reply), expected, "{text}");
    }

    assert_eq!(*server.calls.lock().unwrap(), cases.map(|(text, _)| text));
}

#[tokio::test]
async fn only_tools_that_can_be_called_are_shown() {
    let server = OddServer::start().await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url)])).await;

    assert_eq!(proxy.tools().await, ["work__send"]);
}
