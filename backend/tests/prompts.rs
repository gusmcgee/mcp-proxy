//! Questions that a server asks before it does something, as apps on both versions get them.
//! What the server has deleted, and the calls in its record, are the judge.

mod common;

use axum::{
    Json, Router,
    extract::{RawQuery, State},
    routing::post,
};
use common::{
    old_app::{OldApp, answer},
    *,
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::TcpListener, sync::Barrier, task::JoinSet, time::sleep};

/// The key of another app on the same profile.
const THIRD_APP_KEY: &str = "made-up-key-third-app";

/// Whether the server deleted this for the app that was asked, or says that it didn't.
fn deleted(answer: &Value) -> bool {
    let text = answer["result"]["content"][0]["text"].as_str();
    text.unwrap_or_else(|| panic!("no result: {answer}"))
        .contains("deleted")
}

/// What the app shows for an open question.
fn message(question: &Value) -> &str {
    question["params"]["message"].as_str().unwrap()
}

/// Calls as an app on the newest version, which adds the answers and the state to the call itself.
async fn new_app(proxy: &Proxy, call: &Call, more: Value) -> Reply {
    let mut parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
    for (name, value) in more.as_object().unwrap() {
        parameters[name] = value.clone();
    }
    let key = format!("Bearer {APP_KEY}");
    proxy
        .send_with(&[("authorization", &key)], "tools/call", parameters)
        .await
}

/// How often the server was called with this text, and from which accounts.
async fn callers(server: &TestServer, text: &str) -> Vec<String> {
    let calls = server.calls().await.into_iter();
    calls
        .filter(|call| call.text.as_deref() == Some(text))
        .map(|call| call.account.unwrap())
        .collect()
}

/// Gives each of these calls to an app of its own, old and new by turns, and answers all of them after all are asked.
/// Every other pair of old ones shares a session. Returns what the person allowed.
async fn ask_all_at_once(proxy: &Arc<Proxy>, calls: Vec<Call>) -> Vec<String> {
    let mut random = random();
    let everyone = Arc::new(Barrier::new(calls.len()));
    let mut running = JoinSet::new();
    let mut allowed = Vec::new();
    let mut shared = None;
    for (number, call) in calls.into_iter().enumerate() {
        let (proxy, everyone) = (Arc::clone(proxy), Arc::clone(&everyone));
        let action = *random.choice(&["accept", "decline"]).unwrap();
        let wait = Duration::from_millis(random.u64(0..500));
        if action == "accept" {
            allowed.push(call.text.clone());
        }
        let expected = format!("[{}] Delete {}?", call.login, call.text);
        if number % 2 == 0 {
            let app = match shared.take() {
                Some(app) => app,
                None => {
                    let app = Arc::new(OldApp::open(&proxy, APP_KEY).await);
                    if number % 8 == 0 {
                        shared = Some(Arc::clone(&app));
                    }
                    app
                }
            };
            running.spawn(async move {
                let mut running = app.begin(&call).await;
                let question = running.question().await;
                assert_eq!(message(&question), expected);
                everyone.wait().await;
                sleep(wait).await;
                let status = app.answer(&question, action).await;
                assert_eq!(status, StatusCode::ACCEPTED);
                let end = running.next().await.unwrap();
                assert_eq!(end["id"], running.id);
                assert_eq!(deleted(&end), action == "accept", "{call:?}: {end}");
                assert_eq!(running.next().await, None);
            });
        } else {
            running.spawn(async move {
                let asked = new_app(&proxy, &call, json!({})).await;
                let result = &asked.message["result"];
                assert_eq!(result["resultType"], "input_required", "{asked:?}");
                assert_eq!(message(&result["inputRequests"]["sure"]), expected);
                everyone.wait().await;
                sleep(wait).await;
                let answers = json!({ "inputResponses": { "sure": answer(action) } });
                let end = new_app(&proxy, &call, answers).await.message;
                assert_eq!(deleted(&end), action == "accept", "{call:?}: {end}");
            });
        }
    }
    running.join_all().await;
    allowed.sort();
    allowed
}

#[tokio::test(flavor = "multi_thread")]
async fn each_question_reaches_its_own_call() {
    let server = TestServer::asking(&["work"]).await;
    let proxy = Arc::new(Proxy::start(&server, &logins(&["work"]), &["work"]).await);
    let texts: Vec<_> = (0..40).map(|number| format!("message {number}")).collect();
    let calls = texts.iter().map(|text| Call::new("work", "delete", text));

    let allowed = ask_all_at_once(&proxy, calls.collect()).await;

    let mut deleted = server.deleted().await;
    deleted.sort();
    assert_eq!(deleted, allowed);
    assert!(!allowed.is_empty() && allowed.len() < texts.len());
    for text in texts {
        assert_eq!(callers(&server, &text).await, ["work"; 2], "{text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_answer_goes_through_the_right_login() {
    let server = TestServer::asking(&["work", "home"]).await;
    let logins = logins(&["work", "home"]);
    let proxy = Arc::new(Proxy::start(&server, &logins, &["work", "home"]).await);
    let mut random = random();
    let calls: Vec<_> = (0..40)
        .map(|number| {
            let login = *random.choice(&["work", "home"]).unwrap();
            Call::new(login, "delete", &format!("{login} {number}"))
        })
        .collect();

    let allowed = ask_all_at_once(&proxy, calls.clone()).await;

    let mut deleted = server.deleted().await;
    deleted.sort();
    assert_eq!(deleted, allowed);
    for call in calls {
        let accounts = callers(&server, &call.text).await;
        assert_eq!(accounts, [&*call.login; 2], "{call:?}");
    }
}

#[tokio::test]
async fn an_app_that_leaves_does_nothing() {
    let server = TestServer::asking(&["work"]).await;
    let proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;

    let mut left = Vec::new();
    for way in ["ends its session", "loses its connection", "cancels"] {
        let app = OldApp::open(&proxy, APP_KEY).await;
        let mut call = app.begin(&Call::new("work", "delete", way)).await;
        let question = call.question().await;
        match way {
            "ends its session" => assert_eq!(app.leave().await, StatusCode::ACCEPTED),
            "loses its connection" => drop(call),
            _ => {
                app.cancel(&call).await;
                // Too late.
                app.answer(&question, "accept").await;
            }
        }
        left.push(way);
    }
    // One that stays, so it's clear that an answer would have had an effect.
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = app.begin(&Call::new("work", "delete", "stays")).await;
    let question = call.question().await;
    app.answer(&question, "accept").await;
    assert!(deleted(&call.next().await.unwrap()));

    sleep(Duration::from_secs(5)).await;

    for way in left {
        assert_eq!(callers(&server, way).await.len(), 1, "{way}");
    }
    assert_eq!(server.deleted().await, ["stays"]);
}

#[tokio::test]
async fn an_answer_that_is_no_yes_does_nothing() {
    let server = TestServer::asking(&["work"]).await;
    let proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let app = OldApp::open(&proxy, APP_KEY).await;

    let mut call = app.begin(&Call::new("work", "delete", "closed")).await;
    let question = call.question().await;
    app.answer(&question, "cancel").await;
    assert!(!deleted(&call.next().await.unwrap()));

    let mut call = app.begin(&Call::new("work", "delete", "broken")).await;
    let question = call.question().await;
    let error = json!({ "code": -32603, "message": "It can't show this" });
    let body = json!({ "jsonrpc": "2.0", "id": question["id"], "error": error });
    app.send(Method::POST, Some(&body)).await;
    let end = call.next().await.unwrap();
    let expected = "The login \"work\" asked a question that nobody answered, so nothing was done.";
    assert_eq!(end["error"]["message"], expected);

    assert_eq!(callers(&server, "broken").await.len(), 1);
    assert_eq!(server.deleted().await, [""; 0]);
}

#[tokio::test]
async fn a_session_belongs_to_its_app() {
    let server = TestServer::asking(&["work"]).await;
    let proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    proxy.sql(&format!(
        "insert into app_keys values (sha256('{THIRD_APP_KEY}'), '{PROFILE}')"
    ));
    let owner = OldApp::open(&proxy, APP_KEY).await;
    let mut call = owner.begin(&Call::new("work", "delete", "mine")).await;
    let question = call.question().await;
    let before = server.record().await;

    // An app on the same profile, and one that has its own.
    let mut others = [
        OldApp::open(&proxy, THIRD_APP_KEY).await,
        OldApp::open(&proxy, THIRD_APP_KEY).await,
    ];
    others[1].key = OTHER_APP_KEY.into();
    others[1].url = proxy.url().replace(PROFILE, "another1");
    let mut random = random();
    let made_up = (0..50).map(|_| {
        let digits = format!("{:032x}", random.u128(..));
        let parts = [0..8, 8..12, 12..16, 16..20, 20..32];
        parts.map(|part| &digits[part]).join("-")
    });
    let sessions: Vec<_> = [owner.session.clone()].into_iter().chain(made_up).collect();
    let parameters = json!({ "name": "work__send", "arguments": { "text": "not mine" } });
    let send = json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": parameters });
    let yes = json!({ "jsonrpc": "2.0", "id": question["id"], "result": answer("accept") });
    for other in &mut others {
        for session in &sessions {
            other.session.clone_from(session);
            for (method, body) in [
                (Method::POST, Some(&send)),
                (Method::POST, Some(&yes)),
                (Method::GET, None),
                (Method::DELETE, None),
            ] {
                let status = other.send(method.clone(), body).await.status();
                assert_eq!(status, StatusCode::NOT_FOUND, "{method} {body:?}");
            }
        }
    }

    assert_eq!(server.record().await, before);
    // The owner's session and its question are as they were.
    assert_eq!(
        owner.answer(&question, "accept").await,
        StatusCode::ACCEPTED
    );
    assert!(deleted(&call.next().await.unwrap()));
    assert_eq!(owner.leave().await, StatusCode::ACCEPTED);
    let after = owner.send(Method::POST, Some(&send)).await.status();
    assert_eq!(after, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_session_survives_a_restart() {
    let server = TestServer::asking(&["work"]).await;
    let mut proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let app = Arc::new(OldApp::open(&proxy, APP_KEY).await);
    let works = app.call(&Call::new("work", "send", "before")).await;
    assert!(works["result"]["content"].is_array(), "{works}");

    for round in 0..5 {
        proxy.restart().await;

        // An app may continue with several calls at once.
        let mut running = JoinSet::new();
        for number in 0..20 {
            let app = Arc::clone(&app);
            running.spawn(async move {
                let text = format!("{round} {number}");
                let mut call = app.begin(&Call::new("work", "delete", &text)).await;
                let question = call.question().await;
                assert_eq!(message(&question), format!("[work] Delete {text}?"));
                app.answer(&question, "accept").await;
                assert!(deleted(&call.next().await.unwrap()));
            });
        }
        running.join_all().await;
    }
    assert_eq!(server.deleted().await.len(), 100);
}

/// An app can still show a question from before a restart, and the session is the same.
#[tokio::test]
async fn a_yes_from_before_a_restart_answers_nothing_else() {
    let server = TestServer::asking(&["work"]).await;
    let mut proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut old = Vec::new();
    for number in 0..3 {
        let mut call = app
            .begin(&Call::new("work", "delete", &format!("old {number}")))
            .await;
        old.push(call.question().await);
    }
    proxy.restart().await;

    let mut call = app.begin(&Call::new("work", "delete", "new")).await;
    let question = call.question().await;
    for old in &old {
        app.answer(old, "accept").await;
    }
    sleep(Duration::from_secs(2)).await;
    assert_eq!(server.deleted().await, [""; 0]);

    // The new one still waits for its own answer. Some apps send the number back as text.
    let number = question["id"].as_u64().unwrap();
    assert!(number < 1 << 53, "JavaScript rounds {number}");
    let as_text = json!({ "id": number.to_string() });
    app.answer(&as_text, "accept").await;
    assert!(deleted(&call.next().await.unwrap()));
    assert_eq!(server.deleted().await, ["new"]);
}

#[tokio::test]
async fn a_session_that_nobody_uses_ends_after_a_week() {
    let server = TestServer::start(&["work"]).await;
    let mut proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let unused = OldApp::open(&proxy, APP_KEY).await;
    let used = OldApp::open(&proxy, APP_KEY).await;
    let list = json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list" });
    let status = async |app: &OldApp| app.send(Method::POST, Some(&list)).await.status();

    for _ in 0..6 * 24 {
        proxy.wait_an_hour();
    }
    assert_eq!(status(&used).await, StatusCode::OK);
    for _ in 0..2 * 24 {
        proxy.wait_an_hour();
    }
    assert_eq!(status(&unused).await, StatusCode::NOT_FOUND);
    assert_eq!(status(&used).await, StatusCode::OK);

    // What has expired is deleted at the start, and then once a day.
    assert!(proxy.stored().contains(&unused.session));
    proxy.restart().await;
    wait_for("The end of the unused session", async || {
        (!proxy.stored().contains(&unused.session)).then_some(())
    })
    .await;
    assert_eq!(status(&used).await, StatusCode::OK);
}

#[tokio::test]
async fn two_questions_in_a_row_are_both_asked() {
    let server = TestServer::asking(&["work"]).await;
    let proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;

    let app = OldApp::open(&proxy, APP_KEY).await;
    for (text, second) in [("old no", "decline"), ("old yes", "accept")] {
        let mut call = app.begin(&Call::new("work", "delete_all", text)).await;
        for (words, action) in [("Delete", "accept"), ("Really delete", second)] {
            let question = call.question().await;
            let expected = format!("[work] {words} all of {text}?");
            assert_eq!(message(&question), expected);
            app.answer(&question, action).await;
        }
        let end = call.next().await.unwrap();
        assert_eq!(deleted(&end), second == "accept", "{end}");
    }

    let call = Call::new("work", "delete_all", "new");
    let mut more = json!({});
    for words in ["Delete", "Really delete"] {
        let asked = new_app(&proxy, &call, more).await;
        let result = &asked.message["result"];
        let question = message(&result["inputRequests"]["sure"]);
        assert_eq!(question, format!("[work] {words} all of new?"));
        more = json!({
            "inputResponses": { "sure": answer("accept") },
            "requestState": result["requestState"],
        });
    }
    assert!(deleted(&new_app(&proxy, &call, more).await.message));

    assert_eq!(server.deleted().await, ["old yes", "new"]);
}

const OTHER_KIND: &str = "The login \"work\" asked for something that isn't a form. The proxy only passes on forms, so nothing was done.";

#[tokio::test]
async fn an_unknown_kind_of_question_is_refused() {
    // A server that keeps to the rules, and one that asks no matter what the app can do.
    let server = TestServer::asking(&["work"]).await;
    let polite = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let scripted = ScriptedServer::start().await;
    let rude = scripted.proxy().await;
    let ask = |request: Value| wants(json!({ "other": request }));
    let page = json!({ "mode": "url", "message": "Open this", "url": "https://example.com", "elicitationId": "1" });
    let model = json!({ "messages": [], "maxTokens": 9 });
    let calls = [
        (&polite, "visit", "a page".into()),
        (
            &rude,
            "send",
            ask(json!({ "method": "elicitation/create", "params": page })).to_string(),
        ),
        (
            &rude,
            "send",
            ask(json!({ "method": "sampling/createMessage", "params": model })).to_string(),
        ),
        (
            &rude,
            "send",
            ask(json!({ "method": "roots/list" })).to_string(),
        ),
    ];

    for (proxy, tool, text) in calls {
        let call = Call::new("work", tool, &text);
        let old = OldApp::open(proxy, APP_KEY).await.call(&call).await;
        assert_eq!(old["error"]["message"], OTHER_KIND, "{old}");
        let new = new_app(proxy, &call, json!({})).await;
        assert_eq!(new.message["error"]["message"], OTHER_KIND, "{new:?}");
    }
}

#[tokio::test]
async fn an_app_that_cant_show_questions_is_told() {
    let server = TestServer::asking(&["work"]).await;
    let polite = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let scripted = ScriptedServer::start().await;
    let rude = scripted.proxy().await;
    let form =
        json!({ "message": "Sure?", "requestedSchema": { "type": "object", "properties": {} } });
    let question = json!({ "method": "elicitation/create", "params": form });
    let asks = wants(json!({ "sure": question })).to_string();

    for (proxy, call) in [
        (&polite, Call::new("work", "delete", "unseen")),
        (&rude, Call::new("work", "send", &asks)),
    ] {
        for capabilities in [json!({}), json!({ "elicitation": { "url": {} } })] {
            let app = OldApp::open_with(proxy, APP_KEY, capabilities).await;
            let end = app.call(&call).await;
            let expected = "The login \"work\" asked a question, but this app can't show any, so nothing was done.";
            assert_eq!(end["error"]["message"], expected, "{end}");
        }
    }
    assert_eq!(server.deleted().await, [""; 0]);
}

/// A server that answers each call with what the call's text says. Is that a list, it goes through it call by call.
struct ScriptedServer {
    url: String,
    calls: Calls,
}

/// The parameters of each call.
type Calls = Arc<Mutex<Vec<Value>>>;

/// An answer that asks for these.
fn wants(requests: Value) -> Value {
    json!({ "resultType": "input_required", "inputRequests": requests })
}

impl ScriptedServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let calls = Calls::default();
        let router = Router::new()
            .route("/mcp", post(Self::answer))
            .with_state(Arc::clone(&calls));
        tokio::spawn(async { axum::serve(listener, router).await });
        Self { url, calls }
    }

    async fn proxy(&self) -> Proxy {
        let login = json!({ "label": "work", "url": self.url, "key": key_of("work") });
        let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
        Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await
    }

    /// With `?slow` in its address, it takes its time to say what it can do.
    async fn answer(
        State(calls): State<Calls>,
        RawQuery(query): RawQuery,
        Json(message): Json<Value>,
    ) -> Json<Value> {
        if message["method"] == "server/discover" && query.as_deref() == Some("slow") {
            sleep(Duration::from_secs(1)).await;
        }
        let result = match message["method"].as_str().unwrap() {
            "server/discover" => json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            "tools/list" => {
                let tool = json!({ "name": "send", "inputSchema": { "type": "object" } });
                json!({ "resultType": "complete", "tools": [tool] })
            }
            _ => {
                let mut calls = calls.lock().unwrap();
                let text = message["params"]["arguments"]["text"].as_str().unwrap();
                let earlier = calls
                    .iter()
                    .filter(|call| call["arguments"]["text"] == text);
                let script: Value = serde_json::from_str(text).unwrap();
                let result = match &script {
                    Value::Array(answers) => answers[earlier.count()].clone(),
                    answer => answer.clone(),
                };
                calls.push(message["params"].clone());
                result
            }
        };
        Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result }))
    }
}

/// The states that came with the calls, and the calls' answers to questions.
fn sent(server: &ScriptedServer) -> Vec<(Value, Value)> {
    let calls = std::mem::take(&mut *server.calls.lock().unwrap());
    let sent = |call: &Value| (call["requestState"].clone(), call["inputResponses"].clone());
    calls.iter().map(sent).collect()
}

#[tokio::test]
async fn a_server_that_isnt_ready_is_called_again() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let later = |state: String| json!({ "resultType": "input_required", "requestState": state });
    let done = json!({ "resultType": "complete", "content": [{ "type": "text", "text": "done" }] });
    let mut answers: Vec<_> = (1..=10).map(|n| later(format!("state {n}"))).collect();
    answers.push(done);
    let states: Vec<_> = [json!(null)]
        .into_iter()
        .chain((1..=10).map(|number| json!(format!("state {number}"))))
        .map(|state| (state, json!(null)))
        .collect();

    // Ten times is all right.
    let patient = Call::new("work", "send", &json!(answers).to_string());
    let end = app.call(&patient).await;
    assert_eq!(end["result"]["content"][0]["text"], "done", "{end}");
    assert_eq!(sent(&server), states);

    // More isn't.
    let never = Call::new("work", "send", &later("never".into()).to_string());
    let end = app.call(&never).await;
    let expected = "The login \"work\" didn't work.";
    assert_eq!(end["error"]["message"], expected, "{end}");
    assert_eq!(sent(&server).len(), 11);

    // An app on the newest version does that itself.
    let reply = new_app(&proxy, &patient, json!({ "requestState": "from before" })).await;
    let result = &reply.message["result"];
    assert_eq!(result["requestState"], "state 1", "{reply:?}");
    assert_eq!(sent(&server), [(json!("from before"), json!(null))]);
}

#[tokio::test]
async fn a_cancelled_call_isnt_sent_anymore() {
    // While the server isn't ready.
    let mut server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let later = json!({ "resultType": "input_required", "requestState": "later" });
    let mut answers = vec![later; 6];
    answers.push(json!({ "resultType": "complete" }));
    let send = Call::new("work", "send", &json!(answers).to_string());
    let call = app.begin(&send).await;
    while server.calls.lock().unwrap().is_empty() {
        sleep(Duration::from_millis(10)).await;
    }
    app.cancel(&call).await;
    // Long enough for all of them.
    sleep(Duration::from_secs(3)).await;
    let calls = sent(&server).len();
    assert!(calls < answers.len(), "it was called {calls} times");

    // While the proxy connects.
    server.url += "?slow";
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let call = app.begin(&send).await;
    app.cancel(&call).await;
    sleep(Duration::from_secs(3)).await;
    assert_eq!(sent(&server), []);
}

#[tokio::test]
async fn every_question_of_one_answer_is_asked() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let question = |text: &str| {
        let schema = json!({ "type": "object", "properties": { "sure": { "type": "boolean" } } });
        let form = json!({ "mode": "form", "message": text, "requestedSchema": schema });
        json!({ "method": "elicitation/create", "params": form })
    };
    let mut asks = wants(json!({ "a": question("First?"), "b": question("Second?") }));
    asks["requestState"] = json!("both");
    // Some servers leave out the content when there's nothing to say.
    let script = json!([asks, { "resultType": "complete" }]);

    let mut call = app
        .begin(&Call::new("work", "send", &script.to_string()))
        .await;
    for (expected, action) in [("[work] First?", "decline"), ("[work] Second?", "accept")] {
        let question = call.question().await;
        assert_eq!(message(&question), expected);
        let schema = &question["params"]["requestedSchema"]["properties"];
        assert_eq!(schema["sure"]["type"], "boolean");
        app.answer(&question, action).await;
    }
    let end = call.next().await.unwrap();
    assert!(end["result"].is_object(), "{end}");

    let answers = json!({ "a": answer("decline"), "b": answer("accept") });
    let nothing = (json!(null), json!(null));
    assert_eq!(sent(&server), [nothing, (json!("both"), answers)]);
}
