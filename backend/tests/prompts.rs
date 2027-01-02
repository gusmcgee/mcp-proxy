use crate::common;

use axum::{
    Json, Router,
    body::Body,
    extract::{RawQuery, State},
    response::{IntoResponse, Response},
    routing::post,
};
use common::{
    old_app::{OldApp, answer},
    *,
};
use futures_util::{StreamExt, future::join_all, stream};
use reqwest::{
    Method, StatusCode,
    header::{HeaderMap, HeaderValue},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    convert::Infallible,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::Barrier,
    task::JoinSet,
    time::{sleep, timeout},
};

const KEY_OF_ANOTHER_APP: &str = "made-up-key-third-app";

fn deleted(answer: &Value) -> bool {
    let text = answer["result"]["content"][0]["text"].as_str();
    text.unwrap_or_else(|| panic!("no result: {answer}"))
        .contains("deleted")
}

fn message(question: &Value) -> &str {
    question["params"]["message"].as_str().unwrap()
}

pub async fn new_app(proxy: &Proxy, call: &Call, more: Value) -> Reply {
    let mut parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
    for (name, value) in more.as_object().unwrap() {
        parameters[name] = value.clone();
    }
    let key = format!("Bearer {APP_KEY}");
    proxy
        .send_with(&[("authorization", &key)], "tools/call", parameters)
        .await
}

pub fn answer_to(asked: &Reply, action: &str) -> Value {
    let asked = &asked.message["result"];
    let question = &asked["inputRequests"]["sure"];
    assert!(question.is_object(), "{asked}");
    let mut more = json!({ "inputResponses": { "sure": answer(action) } });
    if let Some(state) = asked.get("requestState") {
        more["requestState"] = state.clone();
    }
    more
}

async fn accounts_that_sent(server: &TestServer, text: &str) -> Vec<String> {
    let calls = server.calls().await.into_iter();
    calls
        .filter(|call| call.text.as_deref() == Some(text))
        .map(|call| call.account.unwrap())
        .collect()
}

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
        let app_is_old = number % 2 == 0;
        let next_old_app_shares_the_session = number % 8 == 0;
        if app_is_old {
            let app = match shared.take() {
                Some(app) => app,
                None => {
                    let app = Arc::new(OldApp::open(&proxy, APP_KEY).await);
                    if next_old_app_shares_the_session {
                        shared = Some(Arc::clone(&app));
                    }
                    app
                }
            };
            running.spawn(async move {
                let mut running = app.begin(&call).await;
                let question = timeout(Duration::from_secs(30), running.question())
                    .await
                    .expect("the question didn't come on the stream of its call");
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
                let end = new_app(&proxy, &call, answer_to(&asked, action)).await;
                let end = end.message;
                assert_eq!(deleted(&end), action == "accept", "{call:?}: {end}");
            });
        }
    }
    running.join_all().await;
    allowed.sort();
    allowed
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
        let accounts = accounts_that_sent(&server, &call.text).await;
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
                app.answer(&question, "accept").await;
            }
        }
        left.push(way);
    }
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = app.begin(&Call::new("work", "delete", "stays")).await;
    let question = call.question().await;
    app.answer(&question, "accept").await;
    assert!(deleted(&call.next().await.unwrap()));

    sleep(Duration::from_secs(5)).await;

    for way in left {
        assert_eq!(accounts_that_sent(&server, way).await.len(), 1, "{way}");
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

    assert_eq!(accounts_that_sent(&server, "broken").await.len(), 1);
    assert_eq!(server.deleted().await, [""; 0]);
}

const WAYS_TO_FORBID_A_CALL: [(&str, &str); 4] = [
    (
        "insert into tools_off (profile_id, login_id, tool)
         select profile_id, login_id, name from profile_logins join tools using (login_id)
         where login_id = (select id from logins where label = 'LOGIN')",
        "is switched off in this profile",
    ),
    (
        "delete from profile_logins using logins where id = login_id and label = 'LOGIN'",
        "No single login has a tool called",
    ),
    (
        "delete from logins where label = 'LOGIN'",
        "No single login has a tool called",
    ),
    (
        "delete from logins where label = 'LOGIN';
         update logins set label = 'LOGIN' where label = 'spare-LOGIN'",
        "was deleted, so",
    ),
];

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_does_nothing_once_the_call_isnt_allowed_anymore() {
    let mut random = random();
    for (change, why) in WAYS_TO_FORBID_A_CALL {
        let server = TestServer::asking(&["work", "home"]).await;
        let names = ["work", "home", "spare-work", "spare-home"];
        let mut logins = logins(&names[..2]);
        logins.extend(names[2..].iter().map(|label| Login {
            label,
            account: "work",
        }));
        let proxy = Proxy::start(&server, &logins, &names).await;
        let mut calls = [0, 1].map(|one| Call::new(names[one], "delete", names[one]));
        random.shuffle(&mut calls);
        let [stopped, allowed] = &calls;

        let app = OldApp::open(&proxy, APP_KEY).await;
        let mut running = Vec::new();
        for call in &calls {
            let mut call = app.begin(call).await;
            let question = call.question().await;
            running.push((call, question));
        }
        proxy.sql(&change.replace("LOGIN", &stopped.login));
        let mut ends = Vec::new();
        for (mut call, question) in running {
            app.answer(&question, "accept").await;
            ends.push(call.next().await.unwrap());
        }

        let refusal = ends[0]["error"]["message"].as_str();
        assert!(
            refusal.is_some_and(|text| text.contains(why)),
            "{change}: {ends:?}"
        );
        assert!(deleted(&ends[1]), "{ends:?}");
        assert_eq!(accounts_that_sent(&server, &stopped.text).await.len(), 1);
        assert_eq!(server.deleted().await, [&*allowed.text]);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_yes_only_reaches_the_login_that_asked() {
    let mut random = random();
    let server = TestServer::asking(&["work", "home"]).await;
    let mut calls = Vec::new();
    for change in ["new note", "new key", "replaced"] {
        for (tool, questions) in [("delete", 1), ("delete_all", 1), ("delete_all", 2)] {
            let label = format!("login-{}", calls.len());
            let text = format!("{:x}", random.u64(..));
            calls.push((change, questions, Call::new(&label, tool, &text)));
        }
    }
    let login = |label: &str, account| json!({ "label": label, "url": server.url(), "key": key_of(account) });
    let logins: Vec<_> = calls
        .iter()
        .flat_map(|(.., call)| {
            let spare = format!("spare-{}", call.login);
            [login(&call.login, "work"), login(&spare, "home")]
        })
        .collect();
    let names: Vec<_> = logins.iter().map(|login| &login["label"]).collect();
    let profile = json!({ "id": PROFILE, "logins": names, "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    let me = proxy.signed_in().await;
    let saved = me.api("GET", "/api/logins", &Value::Null).await.message;
    let saved = saved.as_array().unwrap();
    random.shuffle(&mut calls);
    let older_app = OldApp::open(&proxy, APP_KEY).await;

    join_all(calls.iter().map(async |(change, questions, call)| {
        let mut asked = new_app(&proxy, call, json!({})).await;
        for _ in 1..*questions {
            asked = new_app(&proxy, call, answer_to(&asked, "accept")).await;
        }
        let text = format!("older {}", call.text);
        let mut older = older_app
            .begin(&Call {
                text,
                ..call.clone()
            })
            .await;
        let mut question = older.question().await;
        for _ in 1..*questions {
            older_app.answer(&question, "accept").await;
            question = older.question().await;
        }

        let login = saved.iter().find(|login| login["name"] == *call.login);
        let id = &login.unwrap()["id"];
        let edit = match *change {
            "new note" => Some(json!({ "note": "new" })),
            "new key" => Some(json!({ "key": key_of("home") })),
            _ => None,
        };
        if let Some(edit) = edit {
            let path = format!("/api/logins/{id}");
            let edited = me.api("PATCH", &path, &edit).await;
            assert_eq!(edited.status, 200, "{edited:?}");
        } else {
            let label = &call.login;
            proxy.sql(&format!(
                "delete from logins where id = {id};
                 update logins set label = '{label}' where label = 'spare-{label}'"
            ));
        }

        let mut end = new_app(&proxy, call, answer_to(&asked, "accept")).await;
        older_app.answer(&question, "accept").await;
        let mut older_end = older.next().await.unwrap();
        if *change == "new note" {
            if end.message["result"]["resultType"] == "input_required" {
                end = new_app(&proxy, call, answer_to(&end, "accept")).await;
                older_app.answer(&older_end, "accept").await;
                older_end = older.next().await.unwrap();
            }
            assert!(deleted(&end.message), "{call:?}: {end:?}");
            assert!(deleted(&older_end), "{call:?}: {older_end}");
        } else {
            let (so, advice) = if *questions == 1 {
                ("so your answer wasn't passed on.", " Call the tool again.")
            } else {
                let unknown = "so your answer wasn't passed on, and it isn't known whether the call went through. \
                               Check that before you try again.";
                (unknown, "")
            };
            let expected = format!(
                "The login {:?} was changed or replaced after it asked, {so}{advice}",
                call.login
            );
            assert_eq!(end.message["error"]["message"], expected, "{change}: {end:?}");
            let expected = match *change {
                "replaced" => format!("The login {:?} was deleted, {so}", call.login),
                _ => expected,
            };
            assert_eq!(older_end["error"]["message"], expected, "{change}: {older_end}");
        }
    }))
    .await;

    let mut allowed: Vec<_> = calls
        .iter()
        .filter(|(change, ..)| *change == "new note")
        .flat_map(|(.., call)| [call.text.clone(), format!("older {}", call.text)])
        .collect();
    allowed.sort();
    let mut done = server.deleted().await;
    done.sort();
    assert_eq!(done, allowed);
}

#[tokio::test]
async fn a_session_belongs_to_its_app() {
    let server = TestServer::asking(&["work"]).await;
    let proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    proxy.sql(&format!(
        "insert into app_keys values (sha256('{KEY_OF_ANOTHER_APP}'), '{PROFILE}')"
    ));
    let owner = OldApp::open(&proxy, APP_KEY).await;
    let mut call = owner.begin(&Call::new("work", "delete", "mine")).await;
    let question = call.question().await;
    let before = server.record().await;

    let on_same_profile = OldApp::open(&proxy, KEY_OF_ANOTHER_APP).await;
    let mut on_other_profile = OldApp::open(&proxy, KEY_OF_ANOTHER_APP).await;
    on_other_profile.key = OTHER_APP_KEY.into();
    on_other_profile.url = proxy.url().replace(PROFILE, "another1");
    let mut others = [on_same_profile, on_other_profile];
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
    let unreadable = HeaderValue::from_bytes(b"\xff").unwrap();
    let request = reqwest::Client::new()
        .post(&owner.url)
        .bearer_auth(APP_KEY)
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-11-25")
        .header("mcp-session-id", unreadable)
        .json(&send);
    let status = request.send().await.unwrap().status();
    assert_eq!(status, StatusCode::NOT_FOUND, "an unreadable session");

    assert_eq!(server.record().await, before);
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
    let mut proxy = Proxy::start_on(
        postgres_of_its_own().await,
        &Proxy::setup(&server, &logins(&["work"]), &["work"]),
    )
    .await;
    let app = Arc::new(OldApp::open(&proxy, APP_KEY).await);
    let works = app.call(&Call::new("work", "send", "before")).await;
    assert!(works["result"]["content"].is_array(), "{works}");

    for round in 0..5 {
        proxy.restart().await;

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

#[tokio::test]
async fn a_yes_from_before_a_restart_answers_nothing_else() {
    let server = TestServer::asking(&["work"]).await;
    let mut proxy = Proxy::start_on(
        postgres_of_its_own().await,
        &Proxy::setup(&server, &logins(&["work"]), &["work"]),
    )
    .await;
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

    let number = question["id"].as_u64().unwrap();
    assert!(number < 1 << 53, "JavaScript rounds {number}");
    let as_text = json!({ "id": number.to_string() });
    app.answer(&as_text, "accept").await;
    let end = timeout(Duration::from_secs(30), call.next())
        .await
        .expect("a number sent back as text answers nothing");
    assert!(deleted(&end.unwrap()));
    assert_eq!(server.deleted().await, ["new"]);
}

#[tokio::test]
async fn a_session_that_nobody_uses_ends_after_a_week() {
    const DAY: i64 = 24 * 60 * 60;
    let server = TestServer::start(&["work"]).await;
    let mut proxy = Proxy::start_on(
        postgres_of_its_own().await,
        &Proxy::setup(&server, &logins(&["work"]), &["work"]),
    )
    .await;
    let unused = OldApp::open(&proxy, APP_KEY).await;
    let used = OldApp::open(&proxy, APP_KEY).await;
    let list = json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/list" });
    let status = async |app: &OldApp| app.send(Method::POST, Some(&list)).await.status();

    proxy.wait(6 * DAY);
    assert_eq!(status(&used).await, StatusCode::OK);
    proxy.wait(2 * DAY);
    assert_eq!(status(&unused).await, StatusCode::NOT_FOUND);
    assert_eq!(status(&used).await, StatusCode::OK);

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
        more = answer_to(&asked, "accept");
    }
    assert!(deleted(&new_app(&proxy, &call, more).await.message));

    assert_eq!(server.deleted().await, ["old yes", "new"]);
}

const OTHER_KIND: &str = "The login \"work\" asked for something that isn't a form. The proxy only passes on forms, so nothing was done.";

#[tokio::test]
async fn an_unknown_kind_of_question_is_refused() {
    let server = TestServer::asking(&["work"]).await;
    let polite = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let scripted = ScriptedServer::start().await;
    let rude = scripted.proxy().await;
    let ask = |request: Value| asking_for(json!({ "other": request }));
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
    let asks = asking_for(json!({ "sure": question })).to_string();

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

#[tokio::test]
async fn a_server_that_needs_more_than_forms_isnt_said_to_ask() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let tasks = json!({ "extensions": { "io.modelcontextprotocol/tasks": {} } });
    let error = json!({
        "code": -32021,
        "message": "Missing required client capability",
        "data": { "requiredCapabilities": tasks },
    });
    let call = Call::new("work", "send", &json!({ "error": error }).to_string());
    for capabilities in [json!({}), json!({ "elicitation": {} })] {
        let app = OldApp::open_with(&proxy, APP_KEY, capabilities).await;
        let end = app.call(&call).await;
        let expected = "The login \"work\" needs an app that can do more than show forms, such as run tools as tasks. The proxy only passes on forms, so nothing was done.";
        assert_eq!(end["error"]["message"], expected, "{end}");
    }
}

#[derive(Clone)]
pub(crate) struct ScriptedServer {
    pub url: String,
    pub calls: Calls,
    held: Arc<Mutex<HashMap<[String; 2], HasArrived>>>,
}

type HasArrived = bool;

pub(crate) type Calls = Arc<Mutex<Vec<Value>>>;

pub(crate) fn asking_for(requests: Value) -> Value {
    json!({ "resultType": "input_required", "inputRequests": requests })
}

impl ScriptedServer {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let server = Self {
            url,
            calls: Calls::default(),
            held: Arc::default(),
        };
        let router = Router::new()
            .route("/mcp", post(Self::answer))
            .with_state(server.clone());
        tokio::spawn(async { axum::serve(listener, router).await });
        server
    }

    pub fn hold(&self, query: &str, method: &str) {
        let request = [query, method].map(str::to_owned);
        self.held.lock().unwrap().insert(request, false);
    }

    async fn wait_while_held(&self, query: &str, method: &str) {
        let request = [query, method].map(str::to_owned);
        let is_held = || {
            let mut held = self.held.lock().unwrap();
            held.get_mut(&request).map(|it| *it = true).is_some()
        };
        while is_held() {
            sleep(Duration::from_millis(10)).await;
        }
    }

    pub async fn change_while_held(&self, query: &str, method: &str, change: impl FnOnce()) {
        let request = [query, method].map(str::to_owned);
        let has_arrived = || self.held.lock().unwrap()[&request];
        wait_for("The held request", async || has_arrived().then_some(())).await;
        change();
        self.held.lock().unwrap().remove(&request);
    }

    pub async fn proxy(&self) -> Proxy {
        let login = json!({ "label": "work", "url": self.url, "key": key_of("work") });
        let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
        Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await
    }

    async fn answer(
        State(server): State<Self>,
        RawQuery(query): RawQuery,
        headers: HeaderMap,
        Json(message): Json<Value>,
    ) -> Response {
        if message["method"] == "server/discover" && query.as_deref() == Some("slow") {
            sleep(Duration::from_secs(1)).await;
        }
        let method = message["method"].as_str().unwrap();
        let query = query.unwrap_or_default();
        server.wait_while_held(&query, method).await;
        let result = match method {
            "server/discover" => json!({
                "resultType": "complete",
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            "tools/list" => {
                let about = headers["authorization"].to_str().unwrap();
                let tool = json!({ "name": "send", "description": about, "inputSchema": { "type": "object" } });
                json!({ "resultType": "complete", "tools": [tool] })
            }
            _ => {
                let mut calls = server.calls.lock().unwrap();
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
        let (kind, answer) = match result.get("error") {
            Some(error) => ("error", error),
            None => ("result", &result),
        };
        let answer = json!({ "jsonrpc": "2.0", "id": message["id"], kind: answer });
        let Some(steps) = result["reports"].as_array() else {
            return Json(answer).into_response();
        };
        let token = &message["params"]["_meta"]["progressToken"];
        let says = &result["says"];
        let report = |step| {
            let progress = json!({ "progressToken": token, "progress": step, "message": says });
            let report =
                json!({ "jsonrpc": "2.0", "method": "notifications/progress", "params": progress });
            (format!("report {step}"), report)
        };
        let mut messages: Vec<_> = steps.iter().map(report).collect();
        messages.push(("the answer".to_owned(), answer));
        let events = stream::iter(messages).then(move |(name, message)| {
            let (server, query) = (server.clone(), query.clone());
            async move {
                server.wait_while_held(&query, &name).await;
                Ok::<_, Infallible>(format!("data: {message}\n\n"))
            }
        });
        let events = Body::from_stream(events);
        ([("content-type", "text/event-stream")], events).into_response()
    }
}

fn take_states_and_answers(server: &ScriptedServer) -> Vec<(Value, Value)> {
    let calls = std::mem::take(&mut *server.calls.lock().unwrap());
    let take_states_and_answers =
        |call: &Value| (call["requestState"].clone(), call["inputResponses"].clone());
    calls.iter().map(take_states_and_answers).collect()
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

    let patient = Call::new("work", "send", &json!(answers).to_string());
    let end = app.call(&patient).await;
    assert_eq!(end["result"]["content"][0]["text"], "done", "{end}");
    assert_eq!(take_states_and_answers(&server), states);

    let never = Call::new("work", "send", &later("never".into()).to_string());
    let end = app.call(&never).await;
    let expected = "The login \"work\" didn't work";
    let message = end["error"]["message"].as_str().unwrap();
    assert!(message.starts_with(expected), "{end}");
    assert_eq!(take_states_and_answers(&server).len(), 11);

    let told = json!({ "requestState": "a.b", "resultType": "input_required" });
    let script = Call::new("work", "send", &json!([told, told]).to_string());
    let reply = new_app(&proxy, &script, json!({})).await;
    let state = &reply.message["result"]["requestState"];
    let reply = new_app(&proxy, &script, json!({ "requestState": state })).await;
    assert_eq!(reply.message["result"]["requestState"], *state, "{reply:?}");
    assert_eq!(
        take_states_and_answers(&server),
        [(json!(null), json!(null)), (json!("a.b"), json!(null))]
    );

    let without_state = json!({ "inputResponses": { "sure": answer("accept") } });
    let reply = new_app(&proxy, &script, without_state).await;
    let expected = "The login \"work\" got an answer without the `requestState` that came with its question, so nothing was done.";
    assert_eq!(reply.message["error"]["message"], expected, "{reply:?}");
    assert_eq!(take_states_and_answers(&server), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_more_is_sent_once_the_call_isnt_allowed_anymore() {
    let server = ScriptedServer::start().await;
    let mut cases = Vec::new();
    for (way, held) in [("first", "server/discover"), ("again", "tools/call")] {
        cases.push((format!("{way}-ok"), held, None));
        for (number, change) in WAYS_TO_FORBID_A_CALL.into_iter().enumerate() {
            cases.push((format!("{way}-{number}"), held, Some(change)));
        }
    }
    let labels = cases.iter().flat_map(|(label, ..)| {
        let url = format!("{}?{label}", server.url);
        [label.clone(), format!("spare-{label}")].map(|label| (label, url.clone()))
    });
    let logins: Vec<_> = labels
        .map(|(label, url)| json!({ "label": label, "url": url, "key": key_of("work") }))
        .collect();
    let names: Vec<_> = logins.iter().map(|login| &login["label"]).collect();
    let profile = json!({ "id": PROFILE, "logins": names, "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    assert_eq!(app.tools().await.len(), logins.len());

    let (proxy, app, server) = (&proxy, &app, &server);
    let sent = |text: &str| {
        let calls = server.calls.lock().unwrap();
        calls
            .iter()
            .filter(|call| call["arguments"]["text"] == text)
            .count()
    };
    join_all(cases.iter().map(async |(label, held, change)| {
        let later = json!({ "resultType": "input_required", "requestState": label });
        let done =
            json!({ "resultType": "complete", "content": [{ "type": "text", "text": label }] });
        let text = json!([later, done]).to_string();
        server.hold(label, held);
        let mut call = app.begin(&Call::new(label, "send", &text)).await;
        let forbid = || {
            if let Some((change, _)) = change {
                proxy.sql(&change.replace("LOGIN", label));
            }
        };
        server.change_while_held(label, held, forbid).await;
        let end = call.next().await.unwrap();
        let Some((change, why)) = change else {
            assert!(end["result"].is_object(), "{label}: {end}");
            assert_eq!(sent(&text), 2);
            return;
        };
        let refusal = end["error"]["message"].as_str().unwrap_or_default();
        assert!(refusal.contains(why), "{label}, {change}: {end}");
        let before_the_change = usize::from(*held == "tools/call");
        assert_eq!(sent(&text), before_the_change, "{label}, {change}");
    }))
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_more_is_sent_for_an_app_that_was_removed() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let token = key_of("token");
    proxy.sql(&format!(
        "with access as (
           insert into app_access (app_id, name, profile_id, connected_at, ends_at, code_hash, returns_to, challenge)
           values ('app', 'signed in', '{PROFILE}', now(), now() + interval '1 day', '', '', '') returning id
         )
         insert into app_tokens (hash, access_id, ends_at)
         select sha256('{token}'), id, now() + interval '1 hour' from access"
    ));
    let key = proxy.key_for(&proxy.url());
    let renewed = "update app_tokens set ends_at = now()";
    let without_key = format!("delete from app_keys where hash = sha256('{key}')");
    for (app_key, change, goes_on) in [
        (&token, renewed, true),
        (&token, "delete from app_access", false),
        (&key, &without_key, false),
    ] {
        proxy.sql("update app_tokens set ends_at = now() + interval '1 hour'");
        let app = OldApp::open(&proxy, app_key).await;
        let later = json!({ "resultType": "input_required", "requestState": change });
        let answers = json!([later, { "resultType": "complete", "content": [] }]);
        server.hold("", "tools/call");
        let mut call = app
            .begin(&Call::new("work", "send", &answers.to_string()))
            .await;
        let change_it = || proxy.sql(change);
        server.change_while_held("", "tools/call", change_it).await;
        let end = call.next().await.unwrap();
        let sent = take_states_and_answers(&server).len();
        if goes_on {
            assert!(end["result"].is_object(), "{change}: {end}");
            assert_eq!(sent, 2, "{change}");
        } else {
            let refusal = "This app was disconnected, so nothing was done.";
            assert_eq!(end["error"]["message"], refusal, "{change}: {end}");
            assert_eq!(sent, 1, "{change}");
        }
    }
}

#[tokio::test]
async fn a_call_cancelled_while_the_server_isnt_ready_isnt_repeated() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let later = json!({ "resultType": "input_required", "requestState": "later" });
    let mut answers = vec![later; 6];
    answers.push(json!({ "resultType": "complete" }));
    let send = Call::new("work", "send", &json!(answers).to_string());
    let time_for_all_answers = Duration::from_secs(3);
    let call = app.begin(&send).await;
    while server.calls.lock().unwrap().is_empty() {
        sleep(Duration::from_millis(10)).await;
    }
    app.cancel(&call).await;
    sleep(time_for_all_answers).await;
    let calls = take_states_and_answers(&server).len();
    assert!(calls < answers.len(), "it was called {calls} times");
}

#[tokio::test]
async fn a_call_cancelled_while_the_proxy_connects_isnt_sent() {
    let mut server = ScriptedServer::start().await;
    server.url += "?slow";
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    app.tools().await;
    let done = json!({ "resultType": "complete" }).to_string();
    let send = Call::new("work", "send", &done);
    let call = app.begin(&send).await;
    app.cancel(&call).await;
    wait_for("The end of the cancelled call", async || {
        proxy.logs().contains("isn't needed anymore").then_some(())
    })
    .await;
    assert_eq!(take_states_and_answers(&server), []);

    app.call(&send).await;
    assert_eq!(take_states_and_answers(&server).len(), 1);
}

#[tokio::test]
async fn a_cancelled_call_stops_waiting_for_its_answer() {
    let server = TestServer::asking(&["work"]).await;
    let proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = app.begin(&Call::new("work", "delete", "ignored")).await;
    call.question().await;
    app.cancel(&call).await;

    wait_for("The end of the cancelled call", async || {
        let ended = "asked a question that nobody answered, so nothing was done.";
        proxy.logs().contains(ended).then_some(())
    })
    .await;
    assert_eq!(server.deleted().await, [""; 0]);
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
    let mut asks = asking_for(json!({ "a": question("First?"), "b": question("Second?") }));
    asks["requestState"] = json!("both");
    let without_content = json!({ "resultType": "complete" });
    let script = json!([asks, without_content]);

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
    assert_eq!(
        take_states_and_answers(&server),
        [nothing, (json!("both"), answers)]
    );
}

#[tokio::test]
async fn an_old_server_works_and_doesnt_ask_an_app_that_shows_no_forms() {
    let logins = ["work", "home"];
    let server = TestServer::old(&logins).await;
    let setup = json!({
        "logins": logins.map(|login| json!({ "label": login, "url": server.url(), "key": key_of(login) })),
        "profiles": [{ "id": PROFILE, "logins": logins, "key": APP_KEY }],
    });
    let proxy = Proxy::start_with(&setup).await;
    assert_eq!(proxy.tools().await.len(), 10);
    let app = OldApp::open_with(&proxy, APP_KEY, json!({})).await;

    let mut random = random();
    let calls: Vec<_> = (0..30)
        .map(|number| {
            Call::new(
                random.choice(logins).unwrap(),
                "search",
                &number.to_string(),
            )
        })
        .collect();
    for reply in join_all(calls.iter().map(|call| proxy.call(call))).await {
        assert!(reply.worked(), "{reply:?}");
    }
    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);

    let end = app.call(&Call::new("work", "delete", "unasked")).await;
    assert_eq!(end["result"]["isError"], true, "{end}");
    let why = end["result"]["content"][0]["text"].as_str().unwrap();
    let the_server_says_it_itself = "did not declare the required capability";
    assert!(why.contains(the_server_says_it_itself), "{end}");
    assert_eq!(server.deleted().await, [""; 0]);
}
