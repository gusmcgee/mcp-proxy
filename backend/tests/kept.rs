use crate::access_on_calls::Setup;
use crate::common::{self, *};
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use common::old_app::OldApp;
use futures_util::{future::join, stream::once};
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    future::pending,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::Notify, time::sleep};

#[derive(Default)]
struct Seen {
    sessions: HashMap<String, u32>,
    opened: u32,
    calls: Vec<(String, String)>,
    listened: Vec<String>,
    ended: Vec<String>,
}

#[derive(Clone)]
struct Remembers {
    url: String,
    seen: Arc<Mutex<Seen>>,
    to_a_ping: Arc<Mutex<&'static str>>,
    to_listening: Arc<Mutex<&'static str>>,
    goes_on: Arc<Notify>,
}

impl Remembers {
    async fn start() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Self {
            url: format!("http://{}:{port}/mcp", outside()),
            seen: Arc::default(),
            to_a_ping: Arc::new(Mutex::new("answers")),
            to_listening: Arc::new(Mutex::new("answers")),
            goes_on: Arc::default(),
        };
        let router = Router::new()
            .fallback(Self::answer)
            .with_state(server.clone());
        tokio::spawn(async { axum::serve(listener, router).await });
        server
    }

    fn forget_everything(&self) {
        self.seen.lock().unwrap().sessions.clear();
    }

    fn answers_pings_with(&self, how: &'static str) {
        *self.to_a_ping.lock().unwrap() = how;
    }

    fn answers_listening_with(&self, how: &'static str) {
        *self.to_listening.lock().unwrap() = how;
    }

    fn calls(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.seen.lock().unwrap().calls)
    }

    fn has_ended(&self, session: &str) -> bool {
        let seen = self.seen.lock().unwrap();
        seen.ended.iter().any(|ended| ended == session)
    }

    async fn ends(&self, session: &str) {
        let started = Instant::now();
        while !self.has_ended(session) {
            assert!(started.elapsed() < Duration::from_secs(20), "{session}");
            sleep(Duration::from_millis(100)).await;
        }
    }

    async fn answer(
        State(server): State<Self>,
        method: Method,
        headers: HeaderMap,
        body: String,
    ) -> Response {
        let session = headers.get("mcp-session-id");
        let session = session.map_or("none", |id| id.to_str().unwrap()).to_owned();
        let message: Value = serde_json::from_str(&body).unwrap_or_default();
        let id = message["id"].clone();
        let result = |result: Value| {
            Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
        };
        let error = |id: &Value| {
            let error = json!({ "code": -32601, "message": "Method not found" });
            Json(json!({ "jsonrpc": "2.0", "id": id, "error": error })).into_response()
        };
        let asked = message["method"].as_str().unwrap_or_default();
        match asked {
            "server/discover" => return error(&id),
            "initialize" => {
                let started = result(json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "remembers", "version": "1" },
                }));
                if *server.to_listening.lock().unwrap() == "no session" {
                    return started;
                }
                let mut seen = server.seen.lock().unwrap();
                seen.opened += 1;
                let session = format!("session-{}", seen.opened);
                seen.sessions.insert(session.clone(), 0);
                return ([("mcp-session-id", session)], started).into_response();
            }
            _ => {}
        }
        let known = server.seen.lock().unwrap().sessions.contains_key(&session);
        if !known && session != "none" {
            return StatusCode::NOT_FOUND.into_response();
        }
        if method == Method::DELETE {
            server.seen.lock().unwrap().ended.push(session);
            return StatusCode::OK.into_response();
        }
        if method == Method::GET {
            return server.listen(session).await;
        }
        match asked {
            "ping" => {
                let how = *server.to_a_ping.lock().unwrap();
                match how {
                    "answers" => result(json!({})),
                    "an error" => error(&id),
                    "an error for no request" => error(&Value::Null),
                    _ => pending().await,
                }
            }
            "tools/list" => result(json!({
                "tools": [{ "name": "count", "inputSchema": { "type": "object" } }]
            })),
            "tools/call" => {
                let text = message["params"]["arguments"]["text"].as_str().unwrap();
                let count = {
                    let mut seen = server.seen.lock().unwrap();
                    seen.calls.push((session.clone(), text.to_owned()));
                    let count = seen.sessions.entry(session.clone()).or_default();
                    *count += 1;
                    *count
                };
                if text == "fails without an id" {
                    return (StatusCode::BAD_REQUEST, error(&Value::Null)).into_response();
                }
                if text.starts_with("waits") {
                    server.goes_on.notified().await;
                }
                if text == "waits and fails" {
                    return error(&id);
                }
                let text = format!("{session} call {count}");
                result(json!({ "content": [{ "type": "text", "text": text }] }))
            }
            _ => StatusCode::ACCEPTED.into_response(),
        }
    }

    async fn listen(&self, session: String) -> Response {
        let how = *self.to_listening.lock().unwrap();
        match how {
            "answers" => {}
            "answers after a second" => sleep(Duration::from_secs(1)).await,
            "405" => return StatusCode::METHOD_NOT_ALLOWED.into_response(),
            "500" => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
            _ => pending().await,
        }
        self.seen.lock().unwrap().listened.push(session);
        let silence = once(pending::<io::Result<String>>());
        let events = [("content-type", "text/event-stream")];
        (events, Body::from_stream(silence)).into_response()
    }

    async fn proxy(&self) -> Proxy {
        let login = |label: &str| json!({ "label": label, "url": self.url, "key": key_of(label) });
        let profile = json!({ "id": PROFILE, "logins": ["work", "home"], "key": APP_KEY });
        let logins = [login("work"), login("home")];
        let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
        assert_eq!(proxy.tools().await, ["home__count", "work__count"]);
        proxy
    }
}

async fn calls(app: &OldApp, login: &str, text: &str) -> (String, String) {
    let answer = app.call(&Call::new(login, "count", text)).await;
    let text = answer["result"]["content"][0]["text"].as_str();
    let text = text.unwrap_or_else(|| panic!("{answer}"));
    let (session, count) = text.split_once(' ').unwrap();
    (session.to_owned(), count.to_owned())
}

async fn session_of(app: &OldApp) -> String {
    calls(app, "work", "hello").await.0
}

#[tokio::test]
async fn an_old_server_remembers_each_app_session_by_itself() {
    let server = Remembers::start().await;
    let proxy = server.proxy().await;
    let one = OldApp::open(&proxy, APP_KEY).await;
    let other = OldApp::open(&proxy, APP_KEY).await;

    let mut sessions = Vec::new();
    for (app, login) in [(&one, "work"), (&one, "home"), (&other, "work")] {
        let (session, first) = calls(app, login, "first").await;
        assert_eq!(first, "call 1");
        sessions.push((app, login, session));
    }
    for (app, login, session) in &sessions {
        let second = calls(app, login, "second").await;
        assert_eq!(second, (session.clone(), "call 2".to_owned()));
    }
    let authorization = format!("Bearer {APP_KEY}");
    let session = [
        ("mcp-session-id", &*one.session),
        ("authorization", &authorization),
    ];
    for headers in [&session[1..], &session] {
        let call = json!({ "name": "work__count", "arguments": { "text": "alone" } });
        let new_app = Proxy::send_to(&proxy.url(), headers, "tools/call", call).await;
        assert!(new_app.text.contains("call 1"), "{new_app:?}");
    }
}

#[tokio::test]
async fn first_calls_at_once_share_a_connection() {
    let server = Remembers::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let (one, other) = join(session_of(&app), session_of(&app)).await;
    assert_eq!(one, other);
}

#[tokio::test]
async fn a_call_never_goes_into_a_session_that_has_ended() {
    let server = Remembers::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let first = session_of(&app).await;
    server.forget_everything();
    let second = session_of(&app).await;
    assert_ne!(first, second);

    server.answers_pings_with("an error");
    assert_eq!(session_of(&app).await, second);
    let mut before = second;
    for broken in ["an error for no request", "nothing"] {
        server.answers_pings_with(broken);
        let after = session_of(&app).await;
        assert_ne!(after, before, "{broken}");
        before = after;
    }

    server.answers_pings_with("answers");
    let before = session_of(&app).await;
    app.call(&Call::new("work", "count", "fails without an id"))
        .await;
    assert_ne!(session_of(&app).await, before);
    server.answers_pings_with("nothing");

    let mut waits = app.begin(&Call::new("work", "count", "waits")).await;
    while server.calls().iter().all(|(_, text)| text != "waits") {
        sleep(Duration::from_millis(50)).await;
    }
    let meanwhile = session_of(&app).await;
    server.goes_on.notify_one();
    let waited = waits.end().await["result"].to_string();
    assert!(waited.contains(&meanwhile), "{waited}, {meanwhile}");
}

#[tokio::test]
async fn an_error_that_names_no_call_says_nothing_about_the_call_beside_it() {
    let server = Remembers::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let call = |text| Call::new("work", "count", text);

    let mut beside = app.begin(&call("waits and fails")).await;
    while server.calls().is_empty() {
        sleep(Duration::from_millis(50)).await;
    }
    let unnamed = app.call(&call("fails without an id")).await.to_string();
    assert!(unnamed.contains("isn't known whether"), "{unnamed}");
    server.goes_on.notify_one();
    let beside = beside.end().await;
    assert_eq!(beside["error"]["message"], "Method not found", "{beside}");
}

#[tokio::test]
async fn another_key_gets_another_connection() {
    let server = Remembers::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let before = session_of(&app).await;

    let me = proxy.signed_in().await;
    let logins = me.api("GET", "/api/logins", &Value::Null).await;
    let mut logins = logins.message.as_array().unwrap().iter();
    let id = &logins.find(|login| login["name"] == "work").unwrap()["id"];
    let path = format!("/api/logins/{id}");
    let changed = me
        .api("PATCH", &path, &json!({ "key": key_of("other") }))
        .await;
    assert!(changed.status.is_success(), "{changed:?}");

    let after = session_of(&app).await;
    assert_ne!(after, before);
    server.ends(&before).await;
    proxy.sql("update logins set access_version = access_version + 1");
    assert_ne!(session_of(&app).await, after);
}

#[tokio::test]
async fn a_connection_that_nobody_needs_is_closed() {
    let server = Remembers::start().await;
    let proxy = server.proxy().await;
    let leaves = OldApp::open(&proxy, APP_KEY).await;
    let stays = OldApp::open(&proxy, APP_KEY).await;
    let (left, kept) = (session_of(&leaves).await, session_of(&stays).await);

    leaves.leave().await;
    server.ends(&left).await;
    assert!(!server.has_ended(&kept));

    proxy.be_silent_for(20 * 60);
    assert_eq!(session_of(&stays).await, kept);
    proxy.be_silent_for(20 * 60);
    assert_eq!(session_of(&stays).await, kept);
    proxy.be_silent_for(31 * 60);
    server.ends(&kept).await;
}

#[tokio::test]
async fn a_removed_app_or_login_leaves_no_connection() {
    for remove in ["delete from app_keys", "delete from logins"] {
        let server = Remembers::start().await;
        let proxy = server.proxy().await;
        let app = OldApp::open(&proxy, APP_KEY).await;
        let session = session_of(&app).await;
        proxy.sql(remove);
        server.ends(&session).await;
    }
}

#[tokio::test]
async fn the_first_call_waits_until_the_server_can_ask() {
    for (listening, kept, most) in [
        ("answers after a second", true, 3.0),
        ("405", true, 1.0),
        ("no session", true, 1.0),
        ("500", false, 1.0),
        ("nothing", true, 3.0),
    ] {
        let server = Remembers::start().await;
        let proxy = server.proxy().await;
        server.answers_listening_with(listening);
        let app = OldApp::open(&proxy, APP_KEY).await;
        let started = Instant::now();
        let first = session_of(&app).await;
        let took = started.elapsed().as_secs_f32();
        assert!(took < most, "{listening}: {took}");
        if listening == "answers after a second" {
            assert!(took >= 1.0, "{took}");
        }
        let second = session_of(&app).await;
        assert_eq!(first == second, kept, "{listening}");
    }
}

#[tokio::test]
async fn a_connection_outlives_a_renewed_access_and_hides_the_new_one() {
    let (it, login) = Setup::with_an_old_server().await;
    let app = OldApp::open(&it.proxy, APP_KEY).await;
    let says = async |text: &str| {
        let answer = app.call(&Call::new("work", "send", text)).await;
        answer["result"]["content"][0]["text"].clone()
    };
    let starts = async || {
        let record = it.server.mcp.record().await;
        let starts = record
            .iter()
            .filter(|asked| asked.method.as_deref() == Some("initialize"));
        starts.count()
    };
    assert_eq!(says("hello").await, "work sent hello");
    let before = starts().await;
    it.server.wait(3700).await;
    it.proxy.wait(3700);
    assert_eq!(says("hello again").await, "work sent hello again");
    assert_eq!(it.server.renewals().await, 1);
    let (sign_in, _) = it.store.sign_in(login).await.unwrap().unwrap();
    let access = sign_in.tokens.access.expose_secret();
    assert_eq!(says(access).await, "work sent [hidden]");
    assert_eq!(starts().await, before);
}
