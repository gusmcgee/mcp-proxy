use crate::common;

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use backend::{
    check,
    store::Credential,
    upstream::{
        self, Clients, Failure,
        Speaks::{self, New, Old},
    },
};
use common::*;
use futures_util::{future::join_all, stream::once};
use serde_json::{Value, json};
use std::{
    future::pending,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::Semaphore, time::sleep};
use url::Url;

const PLACES: usize = 100;

#[derive(Default)]
struct Script {
    asked: Vec<String>,
    discover: Vec<&'static str>,
    initialize: Vec<&'static str>,
    everything_else: Vec<&'static str>,
}

fn next(answers: &mut Vec<&'static str>) -> &'static str {
    if answers.len() > 1 {
        answers.remove(0)
    } else {
        answers[0]
    }
}

#[derive(Clone)]
struct Scripted {
    url: Url,
    script: Arc<Mutex<Script>>,
    places: Arc<Semaphore>,
}

impl Scripted {
    async fn start(discover: &[&'static str], initialize: &[&'static str]) -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Self {
            url: format!("http://{}:{port}/mcp", outside()).parse().unwrap(),
            script: Arc::default(),
            places: Arc::new(Semaphore::new(PLACES)),
        };
        server.answers(discover, initialize);
        server.answers_the_rest(&["works"]);
        let router = Router::new()
            .fallback(Self::answer)
            .with_state(server.clone());
        tokio::spawn(async { axum::serve(listener, router).await });
        server
    }

    fn answers(&self, discover: &[&'static str], initialize: &[&'static str]) {
        let mut script = self.script.lock().unwrap();
        script.discover = discover.to_vec();
        script.initialize = initialize.to_vec();
    }

    fn answers_the_rest(&self, everything_else: &[&'static str]) {
        self.script.lock().unwrap().everything_else = everything_else.to_vec();
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.script.lock().unwrap().asked)
    }

    async fn answer(State(server): State<Self>, body: String) -> Response {
        let message: Value = serde_json::from_str(&body).unwrap_or_default();
        let method = message["method"].as_str().unwrap_or_default();
        let how = {
            let mut script = server.script.lock().unwrap();
            script.asked.push(method.into());
            next(match method {
                "server/discover" => &mut script.discover,
                "initialize" => &mut script.initialize,
                _ => &mut script.everything_else,
            })
        };
        let error_with = |code: i32, id: Value| {
            let error = json!({ "code": code, "message": "Not today." });
            Json(json!({ "jsonrpc": "2.0", "id": id, "error": error }))
        };
        let error = |id: Value| error_with(-32000, id);
        let (status, kind) = how.split_once(' ').unwrap_or((how, ""));
        match (status.parse(), kind) {
            (Ok(307), _) => return Redirect::temporary("http://nowhere.invalid").into_response(),
            (Ok(status), kind) => {
                let status = StatusCode::from_u16(status).unwrap();
                return match kind {
                    "" => status.into_response(),
                    "with an error" => (status, error(message["id"].clone())).into_response(),
                    "blaming the request" => {
                        (status, error_with(-32602, message["id"].clone())).into_response()
                    }
                    "with its id as text" => {
                        (status, error(json!(message["id"].to_string()))).into_response()
                    }
                    "in German" => {
                        let why =
                            HeaderValue::from_bytes(b"Bearer error_description=\"ung\xfcltig\"");
                        (status, [("www-authenticate", why.unwrap())]).into_response()
                    }
                    "without an id" => (status, error(Value::Null)).into_response(),
                    "with a foreign id" => (status, error(json!("server-error"))).into_response(),
                    "silent stream" => {
                        let place = server.places.acquire_owned().await;
                        let silence = once(async move {
                            let _place = place;
                            pending::<io::Result<String>>().await
                        });
                        let events = [("content-type", "text/event-stream")];
                        (status, events, Body::from_stream(silence)).into_response()
                    }
                    "page" => (status, "Welcome!").into_response(),
                    "empty stream" => {
                        let events = [("content-type", "text/event-stream")];
                        (status, events, Body::empty()).into_response()
                    }
                    other => panic!("nobody taught it {other}"),
                };
            }
            _ => match how {
                "works" => {}
                "works after six seconds" => sleep(Duration::from_secs(6)).await,
                "says nothing" => {
                    let _place = server.places.acquire_owned().await;
                    pending().await
                }
                other => panic!("nobody taught it {other}"),
            },
        }
        let mut result = match method {
            "server/discover" => json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            "initialize" => json!({
                "protocolVersion": message["params"]["protocolVersion"],
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "scripted", "version": "1" },
            }),
            "tools/list" => json!({
                "tools": [{ "name": "send", "inputSchema": { "type": "object" } }]
            }),
            "tools/call" => json!({ "content": [] }),
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        result["resultType"] = json!("complete");
        Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })).into_response()
    }

    async fn found(&self, known: Option<Speaks>) -> Result<Speaks, Failure> {
        let clients = Clients::new(None).unwrap();
        let (tools, speaks) =
            upstream::tools(&clients, &self.url, &Credential::Open, known).await?;
        assert_eq!(tools.len(), 1);
        Ok(speaks)
    }

    async fn has_no_connection_left(&self) {
        wait_for("The end of every connection", async || {
            (self.places.available_permits() == PLACES).then_some(())
        })
        .await;
    }

    async fn proxy(&self) -> Proxy {
        let login = json!({ "label": "work", "url": self.url, "key": key_of("work") });
        let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
        let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
        assert_eq!(proxy.tools().await, ["work__send"]);
        proxy
    }
}

const REFUSALS: [&str; 16] = [
    "200 with an error",
    "400 with an error",
    "500 with an error",
    "400 without an id",
    "400 with a foreign id",
    "500 without an id",
    "400",
    "404",
    "405",
    "500",
    "501",
    "503",
    "202",
    "200 page",
    "200 empty stream",
    "504",
];

#[tokio::test]
async fn a_server_that_turns_down_the_new_version_for_good_is_old() {
    let cases = REFUSALS.map(async |refusal| {
        for known in [None, Some(New), Some(Old)] {
            let server = Scripted::start(&[refusal], &["works"]).await;
            let speaks = server.found(known).await;
            let speaks = speaks.unwrap_or_else(|failure| panic!("{refusal}: {failure:?}"));
            assert_eq!(speaks, Old, "{refusal}, {known:?}");
        }
    });
    join_all(cases).await;
}

#[tokio::test]
async fn a_new_server_in_trouble_for_a_moment_stays_new() {
    let cases = REFUSALS.map(async |trouble| {
        for known in [None, Some(New)] {
            let server = Scripted::start(&[trouble, "works"], &["works"]).await;
            let speaks = server.found(known).await.unwrap();
            assert_eq!(speaks, New, "{trouble}, {known:?}");
        }
    });
    join_all(cases).await;

    for meanwhile in ["says nothing", "401"] {
        let server = Scripted::start(&["503", meanwhile], &["works"]).await;
        assert_eq!(server.found(Some(New)).await.unwrap(), New, "{meanwhile}");
    }
}

#[tokio::test]
async fn a_silent_server_is_used_but_only_an_unknown_one_counts_as_old() {
    let (soon, in_time) = (5.5, 8.5);
    let cases = [
        ("says nothing", "works", None, Old, in_time),
        ("200 silent stream", "works", None, Old, in_time),
        ("says nothing", "works", Some(Old), Old, soon),
        ("says nothing", "works", Some(New), New, soon),
        ("works after six seconds", "works", None, New, in_time),
        ("works after six seconds", "works", Some(New), New, soon),
        ("works after six seconds", "404", Some(New), New, in_time),
        (
            "works after six seconds",
            "says nothing",
            None,
            New,
            in_time,
        ),
    ];
    let cases = cases.map(async |(discover, initialize, known, expected, most)| {
        let server = Scripted::start(&[discover], &[initialize]).await;
        let started = Instant::now();
        let speaks = server.found(known).await;
        assert_eq!(speaks.unwrap(), expected, "{discover}, {known:?}");
        let took = started.elapsed();
        assert!(took < Duration::from_secs_f32(most), "{took:?}");
        server.has_no_connection_left().await;
    });
    join_all(cases).await;
}

#[tokio::test]
async fn an_old_server_that_learns_the_new_version_is_new() {
    let server = Scripted::start(&["works"], &["works"]).await;
    assert_eq!(server.found(Some(Old)).await.unwrap(), New);
    assert_eq!(server.asked(), ["server/discover", "tools/list"]);
}

#[tokio::test]
async fn a_refused_login_isnt_tried_in_the_old_version() {
    for (answer, expected) in [
        ("401", "needs a sign-in"),
        ("403", "needs a sign-in"),
        ("307", "leads to another one"),
        ("401 in German", "needs a sign-in"),
        ("403 in German", "needs a sign-in"),
    ] {
        let server = Scripted::start(&[answer], &["works"]).await;
        assert!(why_not(&server).await.contains(expected), "{answer}");
        assert_eq!(server.asked(), ["server/discover"], "{answer}");
    }
}

async fn why_not(server: &Scripted) -> String {
    let clients = Clients::new(None).unwrap();
    let found = check::tools(&clients, &server.url, &Credential::Open, None).await;
    found.expect_err("it can be used")
}

#[tokio::test]
async fn the_reason_is_the_old_versions_unless_that_got_no_answer() {
    let cases = [
        ("404", "503", "answers with an error of its own (503)"),
        ("503", "404", "isn't an MCP server"),
        ("404", "401", "needs a sign-in"),
        ("says nothing", "401", "needs a sign-in"),
        (
            "says nothing",
            "503",
            "answers with an error of its own (503)",
        ),
        (
            "503",
            "says nothing",
            "answers with an error of its own (503)",
        ),
        ("503", "202", "answers with an error of its own (503)"),
        (
            "says nothing",
            "says nothing",
            "didn't answer within 10 seconds",
        ),
        (
            "503 without an id",
            "503 without an id",
            "answers with an error of its own. Try",
        ),
        (
            "404",
            "400 with a foreign id",
            "answers with an error of its own. Try",
        ),
        (
            "404",
            "400 with an error",
            "answers with an error of its own. Try",
        ),
        ("404", "400 blaming the request", "isn't an MCP server"),
        ("404", "200 blaming the request", "isn't an MCP server"),
        (
            "404",
            "400 with its id as text",
            "answers with an error of its own. Try",
        ),
    ];
    let cases = cases.map(async |(discover, initialize, expected)| {
        let server = Scripted::start(&[discover], &[initialize]).await;
        let started = Instant::now();
        let reason = why_not(&server).await;
        assert!(
            reason.contains(expected),
            "{discover}, {initialize}: {reason}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(11),
            "{discover}, {initialize}"
        );
    });
    join_all(cases).await;
}

#[tokio::test]
async fn a_server_that_fails_only_after_the_start_says_why() {
    for (answer, expected) in [
        ("401", "needs a sign-in"),
        ("200 with an error", "answers with an error of its own. Try"),
    ] {
        let server = Scripted::start(&["404"], &["works"]).await;
        server.answers_the_rest(&["202", answer]);
        assert!(why_not(&server).await.contains(expected), "{answer}");
    }
}

#[tokio::test]
async fn calls_work_while_a_server_changes_its_version() {
    let server = Scripted::start(&["works"], &["404"]).await;
    let proxy = server.proxy().await;
    let call = async || {
        server.asked();
        let reply = proxy.call(&Call::new("work", "send", "hello")).await;
        assert!(reply.worked(), "{reply:?}");
        server.asked()
    };
    let list = async |speaks: &str| {
        proxy.wait(61);
        proxy.tools().await;
        let is_saved = format!("exists (select from logins where speaks = '{speaks}')");
        wait_for("The version", async || proxy.holds(&is_saved).then_some(())).await;
    };
    let with_new = ["server/discover", "tools/call"];
    let with_old = ["initialize", "notifications/initialized", "tools/call"];
    assert_eq!(call().await, with_new);

    server.answers(&["404"], &["works"]);
    assert_eq!(call().await[1..3], with_old[..2]);
    assert!(proxy.holds("exists (select from logins where speaks = 'new')"));
    list("old").await;
    assert_eq!(call().await, with_old);

    server.answers(&["works"], &["404"]);
    assert_eq!(call().await, [&["initialize"][..], &with_new].concat());
    assert!(proxy.holds("exists (select from logins where speaks = 'old')"));
    list("new").await;
    assert_eq!(call().await, with_new);
}
