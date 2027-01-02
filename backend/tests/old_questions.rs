use crate::access_on_calls::Setup;
use crate::common::{
    old_app::{OldApp, Running, answer},
    *,
};
use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use futures_util::stream::unfold;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    net::TcpListener,
    sync::mpsc::{UnboundedSender, unbounded_channel},
    time::sleep,
};

#[derive(Clone)]
struct OnItsWay {
    session: String,
    id: Value,
    says: UnboundedSender<String>,
}

#[derive(Default)]
struct Seen {
    forms: HashMap<String, bool>,
    apart: HashMap<String, UnboundedSender<String>>,
    calls: HashMap<String, OnItsWay>,
    told: Vec<(Value, Value)>,
    refuses_to_be_heard: bool,
    refuses_answers: u32,
}

#[derive(Clone)]
struct Asks {
    url: String,
    seen: Arc<Mutex<Seen>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Asked {
    InTheCall,
    Apart,
}
use Asked::{Apart, InTheCall};

impl Asks {
    async fn start() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Self {
            url: format!("http://{}:{port}/mcp", outside()),
            seen: Arc::default(),
        };
        let router = Router::new()
            .fallback(Self::hear)
            .with_state(server.clone());
        tokio::spawn(async { axum::serve(listener, router).await });
        server
    }

    async fn hear(
        State(server): State<Self>,
        method: Method,
        headers: HeaderMap,
        body: String,
    ) -> Response {
        let session = headers.get("mcp-session-id");
        let session = session.map_or("", |id| id.to_str().unwrap()).to_owned();
        let message: Value = serde_json::from_str(&body).unwrap_or_default();
        let id = message["id"].clone();
        let result = |result: Value| {
            Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
        };
        let mut seen = server.seen.lock().unwrap();
        if method == Method::GET {
            if seen.refuses_to_be_heard {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            let (says, stream) = a_stream();
            seen.apart.insert(session, says);
            return stream;
        }
        match message["method"].as_str() {
            Some("server/discover") => {
                let error = json!({ "code": -32601, "message": "Method not found" });
                Json(json!({ "jsonrpc": "2.0", "id": id, "error": error })).into_response()
            }
            Some("initialize") => {
                let session = format!("session-{}", seen.forms.len());
                let can = &message["params"]["capabilities"]["elicitation"];
                seen.forms.insert(session.clone(), can["form"].is_object());
                let started = result(json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "asks", "version": "1" },
                }));
                ([("mcp-session-id", session)], started).into_response()
            }
            Some("ping") => result(json!({})),
            Some("tools/list") => {
                let tool = |name| json!({ "name": name, "inputSchema": { "type": "object" } });
                result(json!({ "tools": [tool("one"), tool("two")] }))
            }
            Some("tools/call") => {
                let text = message["params"]["arguments"]["text"].as_str().unwrap();
                let (says, stream) = a_stream();
                let call = OnItsWay { session, id, says };
                seen.calls.insert(text.to_owned(), call);
                stream
            }
            None if seen.refuses_answers > 0 => {
                seen.refuses_answers -= 1;
                StatusCode::SERVICE_UNAVAILABLE.into_response()
            }
            None if !id.is_null() => {
                let told = [&message["result"], &message["error"]];
                let told = told.into_iter().find(|told| !told.is_null()).unwrap();
                seen.told.push((id, told.clone()));
                StatusCode::ACCEPTED.into_response()
            }
            _ => StatusCode::ACCEPTED.into_response(),
        }
    }

    async fn proxy(&self) -> Proxy {
        let login = json!({ "label": "notes", "url": self.url, "key": key_of("work") });
        let profile = json!({ "id": PROFILE, "logins": ["notes"], "key": APP_KEY });
        let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
        assert_eq!(proxy.tools().await, ["notes__one", "notes__two"]);
        proxy
    }

    fn call(&self, text: &str) -> Option<OnItsWay> {
        self.seen.lock().unwrap().calls.get(text).cloned()
    }

    async fn begin(&self, app: &OldApp, tool: &str, text: &str) -> Running {
        let running = app.begin(&Call::new("notes", tool, text)).await;
        wait_for("The server has the call", async || {
            self.call(text).map(|_| ())
        })
        .await;
        running
    }

    fn says(&self, text: &str, way: Asked, message: &Value) {
        let call = self.call(text).unwrap();
        let apart = self.seen.lock().unwrap().apart.get(&call.session).cloned();
        let message = message.to_string();
        let (says, message) = if way == Apart {
            let as_php_writes_it = message.replace('/', r"\/");
            (apart.expect("nobody listens"), as_php_writes_it)
        } else {
            (call.says, message)
        };
        says.send(format!("data: {message}\n\n")).unwrap();
    }

    fn asks(&self, text: &str, way: Asked, question: &str) {
        self.asks_with(text, way, question, &form(question));
    }

    fn asks_with(&self, text: &str, way: Asked, question: &str, parameters: &Value) {
        let question = json!({
            "jsonrpc": "2.0", "id": question, "method": "elicitation/create", "params": parameters,
        });
        self.says(text, way, &question);
    }

    fn takes_back(&self, text: &str, way: Asked, question: &str) {
        let parameters = json!({ "requestId": question });
        let message =
            json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": parameters });
        self.says(text, way, &message);
    }

    fn finish(&self, text: &str) {
        let result = json!({ "content": [{ "type": "text", "text": format!("did {text}") }] });
        let id = self.call(text).unwrap().id;
        let answer = json!({ "jsonrpc": "2.0", "id": id, "result": result });
        self.says(text, InTheCall, &answer);
    }

    fn told_so_far(&self) -> Vec<(Value, Value)> {
        self.seen.lock().unwrap().told.clone()
    }

    async fn told(&self, question: &str) -> Value {
        wait_for("The server hears an answer", async || {
            let told = self.told_so_far();
            let mut told = told.into_iter().filter(|(id, _)| id == question);
            let first = told.next().map(|(_, answer)| answer);
            assert_eq!(told.next(), None, "a second answer");
            first
        })
        .await
    }

    async fn silent_about(&self, question: &str) {
        sleep(Duration::from_secs(1)).await;
        let told = self.told_so_far();
        assert!(told.iter().all(|(id, _)| id != question), "{told:?}");
    }
}

fn form(question: &str) -> Value {
    json!({
        "mode": "form",
        "message": question,
        "requestedSchema": {
            "type": "object", "properties": { "sure": { "type": "boolean" } }, "required": ["sure"],
        },
    })
}

fn a_stream() -> (UnboundedSender<String>, Response) {
    let (says, said) = unbounded_channel::<String>();
    let said = unfold(said, async |mut said| {
        said.recv()
            .await
            .map(|text| (Ok::<_, io::Error>(text), said))
    });
    let events = [("content-type", "text/event-stream")];
    let stream = (events, Body::from_stream(Box::pin(said))).into_response();
    (says, stream)
}

async fn asked(call: &mut Running, question: &str) -> Value {
    let asked = call.question().await;
    assert_eq!(asked["params"]["message"], format!("[notes] {question}"));
    asked
}

async fn did(call: &mut Running, text: &str) {
    let answer = call.hear().await;
    let result = &answer["result"]["content"][0]["text"];
    assert_eq!(result, &format!("did {text}"), "{answer}");
}

async fn says_nothing(call: &mut Running) {
    let heard = tokio::time::timeout(Duration::from_secs(2), call.next()).await;
    assert!(heard.is_err(), "{heard:?}");
}

fn cancel() -> Value {
    json!({ "action": "cancel" })
}

#[tokio::test]
async fn your_answer_reaches_the_server_as_you_gave_it() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    for way in [InTheCall, Apart] {
        for action in ["accept", "decline", "cancel"] {
            let question = format!("{action} {way:?}?");
            let mut call = server.begin(&app, "one", &question).await;
            server.asks(&question, way, &question);
            let form = asked(&mut call, &question).await;
            server.silent_about(&question).await;
            app.answer(&form, action).await;
            assert_eq!(server.told(&question).await, answer(action));
            server.finish(&question);
            did(&mut call, &question).await;
        }

        let question = format!("the app fails {way:?}?");
        let mut call = server.begin(&app, "one", &question).await;
        server.asks(&question, way, &question);
        let form = asked(&mut call, &question).await;
        app.answer_with_an_error(&form).await;
        assert_eq!(server.told(&question).await, cancel());
        server.finish(&question);
        did(&mut call, &question).await;
    }
}

#[tokio::test]
async fn an_unanswered_question_is_cancelled_when_its_call_or_window_ends() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let stays = OldApp::open(&proxy, APP_KEY).await;
    let mut in_stays = server.begin(&stays, "one", "stays").await;
    server.asks("stays", Apart, "stays?");
    let form = asked(&mut in_stays, "stays?").await;

    for way in [InTheCall, Apart] {
        for ending in ["stops", "leaves"] {
            let app = OldApp::open(&proxy, APP_KEY).await;
            let question = format!("{ending} {way:?}?");
            let mut call = server.begin(&app, "one", &question).await;
            server.asks(&question, way, &question);
            let its_form = asked(&mut call, &question).await;
            if ending == "stops" {
                app.cancel(&call).await;
            } else {
                app.leave().await;
            }
            assert_eq!(server.told(&question).await, cancel());
            app.answer(&its_form, "accept").await;
            stays.answer(&its_form, "accept").await;
        }
    }

    server.silent_about("stays?").await;
    stays.answer(&form, "accept").await;
    assert_eq!(server.told("stays?").await, answer("accept"));
    assert_eq!(server.told_so_far().len(), 5);
    server.finish("stays");
    did(&mut in_stays, "stays").await;
}

#[tokio::test]
async fn a_question_while_no_call_runs_is_cancelled() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "over").await;
    server.finish("over");
    did(&mut call, "over").await;
    server.asks("over", Apart, "too late?");
    assert_eq!(server.told("too late?").await, cancel());
}

#[tokio::test]
async fn calls_at_once_each_get_the_answer_to_their_own_question() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut first = server.begin(&app, "one", "first").await;
    let mut second = server.begin(&app, "two", "second").await;

    server.asks("second", InTheCall, "second?");
    let form_of_second = asked(&mut second, "second?").await;
    server.asks("first", InTheCall, "first?");
    let form_of_first = asked(&mut first, "first?").await;
    app.answer(&form_of_second, "accept").await;
    assert_eq!(server.told("second?").await, answer("accept"));
    server.silent_about("first?").await;
    app.answer(&form_of_first, "decline").await;
    assert_eq!(server.told("first?").await, answer("decline"));

    server.asks("second", Apart, "whose?");
    let form = asked(&mut first, "whose?").await;
    server.asks("first", Apart, "and this?");
    says_nothing(&mut first).await;
    app.answer(&form, "accept").await;
    assert_eq!(server.told("whose?").await, answer("accept"));
    let form = asked(&mut first, "and this?").await;
    server.silent_about("and this?").await;
    app.answer(&form, "decline").await;
    assert_eq!(server.told("and this?").await, answer("decline"));
    for (call, text) in [(&mut second, "second"), (&mut first, "first")] {
        server.finish(text);
        did(call, text).await;
    }
}

#[tokio::test]
async fn a_finished_call_waits_for_the_question_it_shows() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut quick = server.begin(&app, "one", "quick").await;
    let mut slow = server.begin(&app, "two", "slow").await;

    server.asks("slow", Apart, "answered?");
    let form = asked(&mut quick, "answered?").await;
    server.finish("quick");
    says_nothing(&mut quick).await;
    app.answer(&form, "accept").await;
    assert_eq!(server.told("answered?").await, answer("accept"));
    did(&mut quick, "quick").await;

    let mut quick = slow;
    slow = server.begin(&app, "one", "slower").await;
    server.asks("slower", Apart, "never answered?");
    let form = asked(&mut quick, "never answered?").await;
    server.asks("slower", Apart, "not shown yet?");
    server.finish("slow");
    says_nothing(&mut quick).await;
    proxy.be_silent_for(110);
    says_nothing(&mut quick).await;
    proxy.be_silent_for(10);
    did(&mut quick, "slow").await;
    assert_eq!(server.told("never answered?").await, cancel());
    app.answer(&form, "accept").await;

    let form = asked(&mut slow, "not shown yet?").await;
    app.answer(&form, "accept").await;
    assert_eq!(server.told("not shown yet?").await, answer("accept"));
    server.finish("slower");
    did(&mut slow, "slower").await;
}

#[tokio::test]
async fn a_call_that_ends_ends_only_its_own_question() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "call").await;
    server.asks("call", InTheCall, "still open?");
    asked(&mut call, "still open?").await;
    let started = Instant::now();
    server.finish("call");
    did(&mut call, "call").await;
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(server.told("still open?").await, cancel());
}

#[tokio::test]
async fn a_yes_counts_only_while_every_tool_that_may_have_asked_is_on() {
    for (way, off, counts) in [
        (InTheCall, "one", false),
        (InTheCall, "two", true),
        (Apart, "one", false),
        (Apart, "two", false),
    ] {
        for other_ends_first in [false, true] {
            let server = Asks::start().await;
            let proxy = server.proxy().await;
            let app = OldApp::open(&proxy, APP_KEY).await;
            let mut shows = server.begin(&app, "one", "shows").await;
            let mut other = server.begin(&app, "two", "other").await;
            server.asks("shows", way, "sure?");
            let form = asked(&mut shows, "sure?").await;
            if other_ends_first {
                server.finish("other");
                did(&mut other, "other").await;
            }
            proxy.turn_off(PROFILE, "notes", off);
            app.answer(&form, "accept").await;
            let expected = if counts { answer("accept") } else { cancel() };
            let case = format!("{way:?}, {off} is off, the other ended first: {other_ends_first}");
            assert_eq!(server.told("sure?").await, expected, "{case}");
            server.finish("shows");
            did(&mut shows, "shows").await;
        }
    }
}

#[tokio::test]
async fn a_yes_counts_only_for_the_login_that_asked() {
    for change in [
        "delete from logins",
        "delete from profile_logins",
        "update logins set access_version = access_version + 1",
    ] {
        for way in [InTheCall, Apart] {
            let server = Asks::start().await;
            let proxy = server.proxy().await;
            let app = OldApp::open(&proxy, APP_KEY).await;
            let mut call = server.begin(&app, "one", "call").await;
            server.asks("call", way, "sure?");
            let form = asked(&mut call, "sure?").await;
            proxy.sql(change);
            app.answer(&form, "accept").await;
            assert_eq!(server.told("sure?").await, cancel(), "{change}, {way:?}");
            server.finish("call");
            did(&mut call, "call").await;
        }
    }
}

#[tokio::test]
async fn a_server_can_take_its_question_back() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "call").await;
    for way in [InTheCall, Apart] {
        let question = format!("never mind {way:?}?");
        server.asks("call", way, &question);
        let old_form = asked(&mut call, &question).await;
        server.takes_back("call", way, &question);

        let next = format!("but this {way:?}?");
        server.asks("call", way, &next);
        let form = asked(&mut call, &next).await;
        app.answer(&old_form, "accept").await;
        server.silent_about(&next).await;
        app.answer(&form, "decline").await;
        assert_eq!(server.told(&next).await, answer("decline"));
        server.silent_about(&question).await;
    }
    server.asks("call", Apart, "one more?");
    asked(&mut call, "one more?").await;
    server.finish("call");
    says_nothing(&mut call).await;
    server.takes_back("call", Apart, "one more?");
    did(&mut call, "call").await;
}

#[tokio::test]
async fn an_open_question_isnt_silence() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut first = server.begin(&app, "one", "first").await;
    let mut second = server.begin(&app, "two", "second").await;

    server.asks("second", Apart, "whose?");
    let form = asked(&mut first, "whose?").await;
    for _ in 0..2 {
        proxy.be_silent_for(200);
        says_nothing(&mut second).await;
    }
    app.answer(&form, "accept").await;
    assert_eq!(server.told("whose?").await, answer("accept"));
    proxy.be_silent_for(200);
    says_nothing(&mut first).await;
    says_nothing(&mut second).await;

    server.asks("second", Apart, "a quick one?");
    let form = asked(&mut first, "a quick one?").await;
    app.answer(&form, "accept").await;
    server.told("a quick one?").await;
    proxy.be_silent_for(200);
    says_nothing(&mut first).await;
    says_nothing(&mut second).await;

    server.asks("first", InTheCall, "mine?");
    asked(&mut first, "mine?").await;
    proxy.be_silent_for(50);
    let ended = second.end().await;
    assert!(
        ended["error"]["message"]
            .as_str()
            .unwrap()
            .contains("four minutes")
    );
    proxy.be_silent_for(300);
    says_nothing(&mut first).await;
    server.finish("first");
    did(&mut first, "first").await;
}

#[tokio::test]
async fn questions_come_through_after_trouble_with_their_stream() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "cut").await;
    let session = server.call("cut").unwrap().session;
    server.seen.lock().unwrap().apart.remove(&session);
    sleep(Duration::from_secs(3)).await;
    server.asks("cut", Apart, "after the cut?");
    asked(&mut call, "after the cut?").await;

    server.seen.lock().unwrap().refuses_to_be_heard = true;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "nobody listens").await;
    server.finish("nobody listens");
    did(&mut call, "nobody listens").await;
    server.seen.lock().unwrap().refuses_to_be_heard = false;
    let mut call = server.begin(&app, "one", "heard").await;
    server.asks("heard", Apart, "heard?");
    asked(&mut call, "heard?").await;
}

#[tokio::test]
async fn only_apps_that_show_forms_are_asked_and_only_forms() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let page = json!({ "mode": "url", "message": "Open this", "url": "https://example.com", "elicitationId": "1" });

    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "call").await;
    for way in [InTheCall, Apart] {
        let question = format!("page {way:?}");
        server.asks_with("call", way, &question, &page);
        assert_eq!(server.told(&question).await["code"], -32602);
    }
    server.finish("call");
    did(&mut call, "call").await;

    let cant = OldApp::open_with(&proxy, APP_KEY, json!({})).await;
    let mut call = server.begin(&cant, "one", "can't show").await;
    let session = server.call("can't show").unwrap().session;
    assert!(!server.seen.lock().unwrap().forms[&session]);
    for way in [InTheCall, Apart] {
        let question = format!("form {way:?}");
        server.asks("can't show", way, &question);
        assert_eq!(server.told(&question).await["code"], -32602);
    }
    server.finish("can't show");
    did(&mut call, "can't show").await;

    let (url, call) = (proxy.url(), Call::new("notes", "one", "new app"));
    let new_app = tokio::spawn(async move { Proxy::call_at(&url, APP_KEY, &call).await });
    wait_for("The server has it", async || server.call("new app")).await;
    server.asks("new app", InTheCall, "a new app?");
    assert_eq!(server.told("a new app?").await["code"], -32602);
    server.finish("new app");
    assert!(new_app.await.unwrap().worked());
}

#[tokio::test]
async fn a_hidden_key_doesnt_change_whose_question_it_is() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut first = server.begin(&app, "one", "first").await;
    let mut second = server.begin(&app, "two", "second").await;
    let form = form(&format!("use {}?", key_of("work")));
    server.asks_with("second", InTheCall, "sure?", &form);
    let form = asked(&mut second, "use [hidden]?").await;
    proxy.turn_off(PROFILE, "notes", "one");
    app.answer(&form, "accept").await;
    assert_eq!(server.told("sure?").await, answer("accept"));
    server.finish("first");
    did(&mut first, "first").await;
}

#[tokio::test]
async fn a_call_that_began_after_a_question_has_nothing_to_do_with_it() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "call").await;
    server.asks("call", Apart, "shown?");
    let form = asked(&mut call, "shown?").await;
    server.asks("call", Apart, "waits?");
    sleep(Duration::from_secs(1)).await;
    let mut later = server.begin(&app, "two", "later").await;
    proxy.turn_off(PROFILE, "notes", "two");

    server.finish("call");
    says_nothing(&mut call).await;
    app.answer(&form, "accept").await;
    did(&mut call, "call").await;
    assert_eq!(server.told("shown?").await, answer("accept"));
    assert_eq!(server.told("waits?").await, cancel());
    server.finish("later");
    did(&mut later, "later").await;
}

#[tokio::test]
async fn a_lost_connection_ends_a_call_with_an_open_question() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "call").await;
    server.asks("call", Apart, "lost?");
    asked(&mut call, "lost?").await;
    let started = Instant::now();
    server.seen.lock().unwrap().calls.clear();
    let answer = call.hear().await;
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(message.contains("it isn't known whether"), "{answer}");
    assert!(started.elapsed() < Duration::from_secs(5));
    assert_eq!(server.told("lost?").await, cancel());
}

#[tokio::test]
async fn an_answer_reaches_a_server_that_was_busy_for_a_moment() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = server.begin(&app, "one", "call").await;
    server.asks("call", Apart, "sure?");
    let form = asked(&mut call, "sure?").await;
    server.seen.lock().unwrap().refuses_answers = 2;
    app.answer(&form, "accept").await;
    assert_eq!(server.told("sure?").await, answer("accept"));
}

#[tokio::test]
async fn a_yes_reaches_the_server_although_the_access_ran_out() {
    let (it, _) = Setup::with_an_old_server().await;
    let app = OldApp::open(&it.proxy, APP_KEY).await;
    for tool in ["delete", "remove"] {
        let mut call = app.begin(&Call::new("work", tool, tool)).await;
        let question = call.question().await;
        it.server.wait(3700).await;
        it.proxy.wait(3700);
        app.answer(&question, "accept").await;
        let end = call.hear().await;
        assert!(end["result"]["isError"] != true, "{end}");
    }
    assert_eq!(it.server.mcp.deleted().await, ["delete", "remove"]);
}

#[tokio::test]
async fn a_form_arrives_as_the_server_wrote_it() {
    let server = Asks::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let or_nothing = json!({ "anyOf": [{ "type": "string" }, { "type": "null" }] });
    let fields = [
        or_nothing,
        json!({ "$ref": "#/$defs/Color" }),
        json!({ "type": "object", "properties": { "of": { "type": "string" } } }),
        json!({ "type": "string", "pattern": "^a+$", "const": "aa", "new": [1, null] }),
        json!({ "type": "integer", "exclusiveMinimum": 0 }),
        json!({ "type": "string", "description": key_of("work") }),
    ];
    for way in [InTheCall, Apart] {
        for (number, field) in fields.iter().enumerate() {
            let question = format!("{number} {way:?}?");
            let form = json!({
                "_meta": { "about": number },
                "mode": null,
                "message": question,
                "requestedSchema": {
                    "$defs": { "Color": { "enum": ["red"], "type": "string" } },
                    "type": "object",
                    "properties": { "z": { "type": "boolean" }, "field": field },
                    "additionalProperties": false,
                },
            });
            let mut call = server.begin(&app, "one", &question).await;
            server.asks_with(&question, way, &question, &form);
            let asked = asked(&mut call, &question).await;
            assert_eq!(asked["params"]["_meta"]["about"], number);
            let fields = form["requestedSchema"].to_string();
            let fields = fields.replace(&key_of("work"), "[hidden]");
            assert!(fields.contains(r#""properties":{"z":"#), "{fields}");
            assert_eq!(asked["params"]["requestedSchema"].to_string(), fields);
            app.answer(&asked, "accept").await;
            assert_eq!(server.told(&question).await, answer("accept"));
            server.finish(&question);
            did(&mut call, &question).await;
        }
    }
}
