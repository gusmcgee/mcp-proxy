use crate::common;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use backend::{
    store::{Credential, Login},
    upstream::{Clients, Connection, Sent, connect_for_one_call},
};
use common::*;
use rmcp::{
    model::{CallToolRequest, CallToolRequestParams, ClientRequest},
    service::PeerRequestOptions,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{join, net::TcpListener, time::sleep};

const LIMIT: usize = 16 * 1024 * 1024;
const ROOM_FOR_THE_REST: usize = 1000;
const JUST_FITS: usize = LIMIT - ROOM_FOR_THE_REST;

#[derive(Default)]
struct BrokenOff {
    answers: HashMap<String, String>,
    calls: usize,
    arrived: usize,
    came_back: usize,
}

#[derive(Clone)]
struct Server {
    url: String,
    broken_off: Arc<Mutex<BrokenOff>>,
}

impl Server {
    async fn start() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Self {
            url: format!("http://{}:{port}/mcp", outside()),
            broken_off: Arc::default(),
        };
        let router = Router::new()
            .route("/mcp", post(Self::answer).get(Self::go_on))
            .layer(DefaultBodyLimit::disable())
            .with_state(server.clone());
        tokio::spawn(async { axum::serve(listener, router).await });
        server
    }

    async fn answer(State(server): State<Self>, Json(message): Json<Value>) -> Response {
        let arguments = &message["params"]["arguments"];
        let result = match message["method"].as_str().unwrap() {
            "server/discover" => json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
                "resultType": "complete",
            }),
            "tools/list" => {
                let tool = json!({ "name": "send", "inputSchema": { "type": "object" } });
                json!({ "tools": [tool], "resultType": "complete" })
            }
            "tools/call" => {
                let text = "x".repeat(arguments["size"].as_u64().unwrap() as usize);
                let content = json!({ "type": "text", "text": text });
                json!({ "content": [content], "resultType": "complete" })
            }
            _ => return StatusCode::ACCEPTED.into_response(),
        };
        let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
        let as_events = |events: String| {
            let kind = [("content-type", "text/event-stream")];
            (kind, events).into_response()
        };
        match arguments["sent"].as_str() {
            None | Some("as JSON") => Json(answer).into_response(),
            Some("as an event") => as_events(format!("data: {answer}\n\n")),
            Some("on a stream that breaks off") => as_events(String::new()),
            Some(event) => {
                {
                    let mut broken_off = server.broken_off.lock().unwrap();
                    let answers = broken_off.answers.entry(event.to_owned()).or_default();
                    *answers += &format!("data: {answer}\n\n");
                    broken_off.arrived += 1;
                }
                server
                    .wait_until(|broken_off| broken_off.arrived >= broken_off.calls)
                    .await;
                as_events(format!("id: {event}\nretry: 500\ndata:\n\n"))
            }
        }
    }

    async fn go_on(State(server): State<Self>, headers: HeaderMap) -> Response {
        let event = headers["last-event-id"].to_str().unwrap();
        server.broken_off.lock().unwrap().came_back += 1;
        server
            .wait_until(|broken_off| broken_off.came_back >= broken_off.calls)
            .await;
        let answers = server.broken_off.lock().unwrap().answers[event].clone();
        let kind = [("content-type", "text/event-stream")];
        (kind, answers).into_response()
    }

    async fn wait_until(&self, is_so: fn(&BrokenOff) -> bool) {
        while !is_so(&self.broken_off.lock().unwrap()) {
            sleep(Duration::from_millis(10)).await;
        }
    }

    fn breaks_off_together(&self, calls: usize) {
        *self.broken_off.lock().unwrap() = BrokenOff {
            calls,
            ..BrokenOff::default()
        };
    }

    async fn connection(&self) -> Connection {
        let login = Login {
            id: 1,
            label: "work".into(),
            url: self.url.parse().unwrap(),
            note: String::new(),
            credential: Credential::Open,
            tools_read: true,
            access_version: 1,
            speaks: None,
        };
        let clients = Clients::new(None).unwrap();
        let connection = connect_for_one_call(&clients, &login).await;
        connection.unwrap_or_else(|failure| panic!("{failure:?}"))
    }

    async fn proxy(&self) -> Proxy {
        let login = json!({ "label": "work", "url": self.url, "key": key_of("work") });
        let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
        let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
        assert_eq!(proxy.tools().await, ["work__send"]);
        proxy
    }
}

async fn call(proxy: &Proxy, arguments: &Value) -> Result<usize, String> {
    let body = json!({ "name": "work__send", "arguments": arguments });
    let key = format!("Bearer {APP_KEY}");
    let answer = proxy.send(Some(&key), "tools/call", body).await;
    if answer.status != 200 {
        return Err(format!("HTTP {}", answer.status));
    }
    let text = answer.message["result"]["content"][0]["text"].as_str();
    let error = answer.message["error"]["message"].as_str();
    text.map(str::len)
        .ok_or_else(|| error.unwrap_or_default().to_owned())
}

const TOO_BIG: &str = "The server of the login \"work\" sent an answer that is too big. It can have up to 16 MB. \
                       The call may have gone through, so check that before you try again.";

#[tokio::test]
async fn an_answer_arrives_up_to_its_limit_and_is_explained_above() {
    let server = Server::start().await;
    let proxy = server.proxy().await;
    for (place, sent) in ["as JSON", "as an event", "picked up later"]
        .iter()
        .enumerate()
    {
        let answer = async |size| {
            server.breaks_off_together(1);
            call(&proxy, &json!({ "sent": sent, "size": size })).await
        };
        assert_eq!(answer(JUST_FITS).await, Ok(JUST_FITS), "{sent}");
        assert_eq!(answer(LIMIT).await, Err(TOO_BIG.into()), "{sent}");
        assert!(proxy.logs().contains(TOO_BIG), "{sent}");
        assert!(proxy.holds("exists (select from logins where problem is null)"));
        let calls = proxy.ended_calls(2 * (place + 1)).await;
        let end = |call: &Value| (call["outcome"].clone(), call["reason"].clone());
        let fits = calls
            .iter()
            .filter(|call| end(call) == (json!("worked"), Value::Null));
        let too_large = calls
            .iter()
            .filter(|call| end(call) == (json!("not_known"), json!("too_large")));
        assert_eq!(
            (fits.count(), too_large.count()),
            (place + 1, place + 1),
            "{sent}"
        );
    }
}

#[tokio::test]
async fn a_request_may_be_as_large_as_an_answer() {
    let server = Server::start().await;
    let proxy = server.proxy().await;
    let with = |size| json!({ "size": 1, "filling": "x".repeat(size) });
    assert_eq!(call(&proxy, &with(JUST_FITS)).await, Ok(1));
    let refused = call(&proxy, &with(LIMIT)).await;
    assert_eq!(refused, Err("HTTP 413 Payload Too Large".into()));
}

async fn begin(connection: &Connection, sent: &str, size: usize) -> Sent {
    let arguments = json!({ "sent": sent, "size": size });
    let mut params = CallToolRequestParams::new("send");
    params.arguments = arguments.as_object().cloned();
    let request = ClientRequest::CallToolRequest(CallToolRequest::new(params));
    let sent = connection.send(request, PeerRequestOptions::no_options());
    sent.await.unwrap()
}

async fn answer_was_too_large(mut sent: Sent) -> bool {
    let failed = (&mut sent.request.rx).await.unwrap().is_err();
    let was_too_large = sent.answer_was_too_large();
    assert!(failed || !was_too_large);
    was_too_large
}

#[tokio::test]
async fn a_large_answer_is_only_said_of_the_call_it_was_for() {
    let server = Server::start().await;
    let connection = server.connection().await;
    for sent in [
        "as JSON",
        "as an event",
        "picked up later",
        "picked up later",
    ] {
        let large = begin(&connection, sent, LIMIT).await;
        assert!(answer_was_too_large(large).await, "{sent}");
        let cut_off = begin(&connection, "on a stream that breaks off", 1).await;
        assert!(!answer_was_too_large(cut_off).await, "{sent}");
    }
}

#[tokio::test]
async fn streams_picked_up_together_are_told_apart_if_their_events_are() {
    let server = Server::start().await;
    let connection = server.connection().await;
    for (events, known) in [(["first", "second"], true), (["same", "same"], false)] {
        server.breaks_off_together(2);
        let large = begin(&connection, events[0], LIMIT).await;
        let other = begin(&connection, events[1], 1).await;
        let (large, other) = join!(answer_was_too_large(large), answer_was_too_large(other));
        assert_eq!((large, other), (known, false), "{events:?}");
    }
}
