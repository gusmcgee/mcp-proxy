use crate::{
    common,
    problems::MoodyServer,
    prompts::{ScriptedServer, answer_to, asking_for, new_app},
};

use common::{
    old_app::{OldApp, answer},
    *,
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::time::{sleep, timeout};

const NOT_KNOWN: &str =
    "it isn't known whether the call went through. Check that before you try again.";

fn endings(calls: &[Value]) -> Vec<Value> {
    let ending = |call: &Value| json!([call["outcome"], call["reason"]]);
    calls.iter().map(ending).collect()
}

fn why(answer: &Value) -> &str {
    let why = answer["error"]["message"].as_str();
    why.unwrap_or_else(|| panic!("no error: {answer}"))
}

fn question(text: &str) -> Value {
    let schema = json!({ "type": "object", "properties": { "sure": { "type": "boolean" } } });
    let form = json!({ "mode": "form", "message": text, "requestedSchema": schema });
    let asked = json!({ "method": "elicitation/create", "params": form });
    asking_for(json!({ "sure": asked }))
}

fn done() -> Value {
    json!({ "resultType": "complete", "content": [] })
}

fn send(script: &Value) -> Call {
    Call::new("work", "send", &script.to_string())
}

#[tokio::test]
async fn each_end_of_a_call_is_saved() {
    let server = MoodyServer::start().await;
    let (proxy, _) = server.proxy().await;
    let cases = [
        ("works", "works", "worked", None),
        ("says no", "works", "tool_error", None),
        ("is busy", "works", "not_known", Some("server_error")),
        (
            "says no to nobody",
            "works",
            "not_known",
            Some("server_error"),
        ),
        ("ends early", "works", "not_known", Some("cut_off")),
        ("cuts off", "works", "not_known", Some("cut_off")),
        ("talks nonsense", "works", "not_known", Some("unusable")),
        ("refuses", "works", "not_done", Some("refused")),
        (
            "wants more access",
            "works",
            "not_done",
            Some("more_access"),
        ),
        ("works", "refuses", "not_done", Some("refused")),
        (
            "works",
            "wants more access",
            "not_done",
            Some("more_access"),
        ),
        ("works", "is busy", "not_done", Some("unreachable")),
        ("works", "cuts off", "not_done", Some("unreachable")),
        ("works", "talks nonsense", "not_done", Some("unusable")),
        ("works", "leads elsewhere", "not_done", Some("unusable")),
    ];
    for (calls, everything_else, ..) in cases {
        server.set(calls, everything_else);
        proxy.call(&Call::new("work", "send", calls)).await;
    }
    let saved = proxy.ended_calls(cases.len()).await;
    for (call, (calls, everything_else, outcome, reason)) in saved.iter().zip(cases) {
        let ending = json!([call["outcome"], call["reason"]]);
        assert_eq!(
            ending,
            json!([outcome, reason]),
            "{calls}, {everything_else}"
        );
    }
}

#[tokio::test]
async fn a_call_whose_server_restarts_ends_within_seconds() {
    let server = MoodyServer::start().await;
    let (proxy, _) = server.proxy().await;
    for mood in ["restarts and answers 404", "restarts and answers 400"] {
        server.set(mood, "works");
        let call = Call::new("work", "send", mood);
        let ended = timeout(Duration::from_secs(10), proxy.call(&call)).await;
        let answer = ended.expect(mood).message;
        assert!(why(&answer).contains(NOT_KNOWN), "{mood}: {answer}");
    }
    let cut_off = json!(["not_known", "cut_off"]);
    assert_eq!(
        endings(&proxy.ended_calls(2).await),
        [cut_off.clone(), cut_off]
    );
}

#[tokio::test]
async fn a_row_says_who_called_what_when_and_how_long() {
    let server = TestServer::open_and_working().await;
    let login = json!({ "label": "notes", "url": server.url(), "key": "" });
    let profile = json!({ "id": PROFILE, "logins": ["notes"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    let token = key_of("token");
    proxy.sql(&format!(
        "update profiles set name = 'Garden';
         with access as (
           insert into app_access (app_id, name, profile_id, connected_at, ends_at, code_hash, returns_to, challenge)
           values ('app', 'Laptop', '{PROFILE}', now(), now() + interval '1 day', '', '', '') returning id
         )
         insert into app_tokens (hash, access_id, ends_at)
         select sha256('{token}'), id, now() + interval '1 hour' from access"
    ));
    let app = OldApp::open(&proxy, &token).await;
    let mut call = app.begin(&Call::new("notes", "work", "silent")).await;
    server.works_on(&["silent"]).await;
    proxy.be_silent_for(241);
    call.end().await;

    let saved = proxy.ended_calls(1).await;
    let row = &saved[0];
    for (column, expected) in [
        ("login", "notes"),
        ("profile", "Garden"),
        ("app", "Laptop"),
        ("tool", "work"),
        ("outcome", "not_known"),
        ("reason", "silent"),
    ] {
        assert_eq!(row[column], expected, "{column}");
    }
    let seconds = row["took_ms"].as_i64().unwrap() / 1000;
    assert!((241..270).contains(&seconds), "{row}");
    assert!(row["login_id"].is_i64(), "{row}");
    proxy.sql(
        "do $$ begin
           assert (select now() - began_at between interval '0' and interval '30 seconds' from calls);
         end $$;
         delete from logins; delete from profiles",
    );

    let mut expected = row.clone();
    expected["login_id"] = Value::Null;
    assert_eq!(proxy.saved_calls().await, [expected]);
}

#[tokio::test]
async fn a_question_that_ends_a_call_is_saved() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let blind = OldApp::open_with(&proxy, APP_KEY, json!({})).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let asks = send(&json!([question("Sure?"), done()]));
    let page = json!({ "mode": "url", "message": "Open", "url": "https://example.com", "elicitationId": "1" });
    let other = asking_for(json!({ "other": { "method": "elicitation/create", "params": page } }));

    blind.call(&asks).await;
    app.call(&send(&other)).await;
    let asks = send(&json!([question("Surely?"), done()]));
    new_app(&proxy, &asks, json!({})).await;
    let asks = send(&json!([question("Really?"), done()]));
    let mut ignored = app.begin(&asks).await;
    let asked = ignored.question().await;
    app.answer_with_an_error(&asked).await;
    ignored.end().await;
    let asks = send(&json!([question("Certain?"), done()]));
    let mut stopped = app.begin(&asks).await;
    stopped.question().await;
    app.cancel(&stopped).await;
    let wrong = json!({ "resultType": "complete", "content": [], "isError": true });
    app.call(&send(&wrong)).await;

    let sent = server.calls.lock().unwrap().clone();
    assert_eq!(sent.len(), 6);
    assert!(sent.iter().all(|call| call["inputResponses"].is_null()));
    let saved = proxy.ended_calls(6).await;
    let expected = [
        json!(["not_done", "cant_show"]),
        json!(["not_done", "not_supported"]),
        json!(["asked", null]),
        json!(["not_done", "nobody_answered"]),
        json!(["stopped", null]),
        json!(["tool_error", null]),
    ];
    assert_eq!(endings(&saved), expected);
}

#[tokio::test]
async fn a_result_is_saved_although_the_app_cancelled_its_call() {
    let server = TestServer::open_and_working().await;
    let login = json!({ "label": "notes", "url": server.url(), "key": "" });
    let profile = json!({ "id": PROFILE, "logins": ["notes"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let call = app.begin(&Call::new("notes", "work", "stopped")).await;
    server.works_on(&["stopped"]).await;
    app.cancel(&call).await;
    server.finish("stopped").await;
    let saved = proxy.ended_calls(1).await;
    assert_eq!(endings(&saved), [json!(["worked", null])]);
}

const CHANGES: [(&str, &str); 3] = [
    (
        "delete from logins where label = 'work';
         update logins set label = 'work' where label = 'spare'",
        "was deleted",
    ),
    ("delete from profile_logins", "No single login has a tool"),
    (
        "alter table tools_off rename to gone",
        "itself has a problem",
    ),
];

#[tokio::test(flavor = "multi_thread")]
async fn after_an_answer_nothing_done_is_only_said_when_its_certain() {
    for (rounds, earlier_answer_arrived) in [(1, false), (2, true)] {
        for (change, what) in CHANGES {
            let server = ScriptedServer::start().await;
            let login = |label| json!({ "label": label, "url": server.url, "key": key_of("work") });
            let profile = json!({ "id": PROFILE, "logins": ["work", "spare"], "key": APP_KEY });
            let setup = json!({ "logins": [login("work"), login("spare")], "profiles": [profile] });
            let proxy = Proxy::start_with(&setup).await;
            let app = OldApp::open(&proxy, APP_KEY).await;
            let call = send(&json!([question("First?"), question("Second?"), done()]));
            let mut running = app.begin(&call).await;
            let mut asked = running.question().await;
            for _ in 1..rounds {
                app.answer(&asked, "accept").await;
                asked = running.question().await;
            }
            proxy.sql(change);
            app.answer(&asked, "accept").await;
            let end = running.end().await;

            let message = why(&end);
            assert!(message.contains(what), "{change}: {end}");
            assert!(message.contains("our answer wasn't passed on"), "{end}");
            assert!(!message.contains("nothing was done"), "{end}");
            assert!(!message.contains("safe to try again"), "{end}");
            assert_eq!(
                message.contains(NOT_KNOWN),
                earlier_answer_arrived,
                "{change}: {end}"
            );
            assert_eq!(server.calls.lock().unwrap().len(), rounds);
            let outcome = if earlier_answer_arrived {
                "not_known"
            } else {
                "not_done"
            };
            let reason = if change.contains("tools_off") {
                "own_problem"
            } else {
                "not_allowed_anymore"
            };
            let saved = proxy.ended_calls(1).await;
            assert_eq!(endings(&saved), [json!([outcome, reason])], "{change}");
        }
    }
}

#[tokio::test]
async fn an_unanswered_second_question_leaves_it_unknown() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let page = json!({ "mode": "url", "message": "Open", "url": "https://example.com", "elicitationId": "1" });
    let other = asking_for(json!({ "other": { "method": "elicitation/create", "params": page } }));
    let needs_more = json!({ "error": { "code": -32021, "message": "More", "data": {} } });
    for (second, what) in [
        (question("Second?"), "asked a question that nobody answered"),
        (other, "asked for something that isn't a form"),
        (needs_more, "asked for something that isn't a form"),
    ] {
        let call = send(&json!([question("First?"), second]));
        let mut running = app.begin(&call).await;
        let first = running.question().await;
        app.answer(&first, "accept").await;
        let mut end = running.hear().await;
        if end["method"] == "elicitation/create" {
            app.answer_with_an_error(&end).await;
            end = running.end().await;
        }
        let message = why(&end);
        assert!(message.contains(what), "{end}");
        assert!(message.contains(NOT_KNOWN), "{end}");
        assert!(!message.contains("nothing was done"), "{end}");
    }
    let saved = proxy.ended_calls(3).await;
    let expected = [
        json!(["not_known", "nobody_answered"]),
        json!(["not_known", "not_supported"]),
        json!(["not_known", "not_supported"]),
    ];
    assert_eq!(endings(&saved), expected);
}

#[tokio::test]
async fn an_app_that_is_removed_after_its_answer_leaves_it_unknown() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let later = json!({ "resultType": "input_required", "requestState": "later" });
    let call = send(&json!([question("First?"), later, done()]));
    let mut running = app.begin(&call).await;
    let asked = running.question().await;
    server.hold("", "tools/call");
    app.answer(&asked, "accept").await;
    let remove = || proxy.sql("delete from app_keys");
    server.change_while_held("", "tools/call", remove).await;
    let end = running.end().await;
    assert_eq!(
        why(&end),
        format!("This app was disconnected, so {NOT_KNOWN}")
    );
    assert_eq!(server.calls.lock().unwrap().len(), 2);
    let saved = proxy.ended_calls(1).await;
    assert_eq!(
        endings(&saved),
        [json!(["not_known", "not_allowed_anymore"])]
    );
}

#[tokio::test]
async fn a_new_app_hears_it_too() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let call = send(&json!([question("First?"), question("Second?"), done()]));
    let first = new_app(&proxy, &call, json!({})).await;
    let second = new_app(&proxy, &call, answer_to(&first, "accept")).await;
    proxy.sql("update logins set access_version = access_version + 1");

    let end = new_app(&proxy, &call, answer_to(&first, "accept")).await;
    let refused = "The login \"work\" was changed or replaced after it asked, so your answer wasn't passed on. Call the tool again.";
    assert_eq!(why(&end.message), refused);
    let end = new_app(&proxy, &call, answer_to(&second, "accept")).await;
    let unknown = format!(
        "The login \"work\" was changed or replaced after it asked, so your answer wasn't passed on, and {NOT_KNOWN}"
    );
    assert_eq!(why(&end.message), unknown);

    assert_eq!(server.calls.lock().unwrap().len(), 2);
    let saved = proxy.ended_calls(4).await;
    let expected = [
        json!(["asked", null]),
        json!(["asked", null]),
        json!(["not_done", "not_allowed_anymore"]),
        json!(["not_known", "not_allowed_anymore"]),
    ];
    assert_eq!(endings(&saved), expected);
}

#[tokio::test]
async fn an_answer_that_a_server_cant_get_isnt_said_to_arrive() {
    let server = MoodyServer::start().await;
    let (proxy, _) = server.proxy().await;
    server.set("works", "refuses");
    let call = Call::new("work", "send", "");
    let answers = json!({ "sure": answer("accept") });
    let unknown = format!(" Because of that, your answer wasn't passed on, and {NOT_KNOWN}");
    for (state, ending) in [
        ("1-1", " Because of that, your answer wasn't passed on."),
        ("1-1+", &unknown),
    ] {
        let more = json!({ "requestState": state, "inputResponses": answers });
        let end = new_app(&proxy, &call, more).await;
        assert!(why(&end.message).ends_with(ending), "{end:?}");
    }
    let saved = proxy.ended_calls(2).await;
    let expected = [
        json!(["not_done", "refused"]),
        json!(["not_known", "refused"]),
    ];
    assert_eq!(endings(&saved), expected);
}

#[tokio::test]
async fn nothing_that_was_sent_or_asked_is_saved() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let answers = [
        question("A question with a secret"),
        json!({ "resultType": "complete", "content": [{ "type": "text", "text": "secret result" }] }),
    ];
    let mut running = app.begin(&send(&json!(answers))).await;
    let asked = running.question().await;
    app.answer(&asked, "accept").await;
    assert!(running.end().await["result"].is_object());
    let error = json!({ "error": { "code": -32602, "message": "secret error" } });
    app.call(&send(&error)).await;

    let saved = json!(proxy.ended_calls(2).await).to_string();
    let port = server.url.split([':', '/']).nth(4).unwrap();
    for secret in ["secret", "sure", "accept", &key_of(""), "127.0.0.1", port] {
        assert!(!saved.contains(secret), "{secret:?} is in {saved}");
    }
}

#[tokio::test]
async fn a_start_finishes_the_record() {
    let server = TestServer::open_and_working().await;
    let login = json!({ "label": "notes", "url": server.url(), "key": "" });
    let profile = json!({ "id": PROFILE, "logins": ["notes"], "key": APP_KEY });
    let mut proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let _call = app.begin(&Call::new("notes", "work", "killed")).await;
    server.works_on(&["killed"]).await;
    wait_for("The row of a running call", async || {
        let saved = proxy.saved_calls().await;
        (saved.len() == 1 && saved[0]["outcome"].is_null()).then_some(())
    })
    .await;
    proxy.sql(
        "insert into calls (began_at, login, profile, app, tool, outcome)
         select now() - age, 'notes', 'Garden', 'Laptop', tool, 'worked'
         from (values (interval '7 days 1 minute', 'old'), (interval '6 days 23 hours', 'newer')) as it (age, tool)",
    );

    proxy.kill_and_start_again().await;

    wait_for("The end of the old row", async || {
        let saved = proxy.saved_calls().await;
        let tools: Vec<_> = saved.iter().map(|call| &call["tool"]).collect();
        (tools == ["work", "newer"]).then_some(())
    })
    .await;
    let ended = json!(["not_known", "app_ended"]);
    let untouched = json!(["worked", null]);
    assert_eq!(endings(&proxy.saved_calls().await), [ended, untouched]);
}

#[tokio::test]
async fn a_call_works_while_the_database_is_down() {
    let server = TestServer::open_and_working().await;
    let login = json!({ "label": "notes", "url": server.url(), "key": "" });
    let profile = json!({ "id": PROFILE, "logins": ["notes"], "key": APP_KEY });
    let setup = json!({ "logins": [login], "profiles": [profile] });
    let proxy = Proxy::start_on(postgres_of_its_own().await, &setup).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = app.begin(&Call::new("notes", "work", "through")).await;
    server.works_on(&["through"]).await;
    wait_for("The row of a running call", async || {
        (proxy.saved_calls().await.len() == 1).then_some(())
    })
    .await;
    proxy.stop_database();
    server.finish("through").await;
    let end = call.end().await;
    assert!(end["result"]["content"].is_array(), "{end}");
    wait_for("The line in the log", async || {
        proxy.logs().contains("1 call is missing").then_some(())
    })
    .await;
    proxy.start_database().await;
    wait_for("The end of a row that will never end", async || {
        proxy.saved_calls().await.is_empty().then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_stop_removes_the_row_of_a_call_whose_end_was_lost() {
    let server = TestServer::open_and_working().await;
    let login = json!({ "label": "notes", "url": server.url(), "key": "" });
    let profile = json!({ "id": PROFILE, "logins": ["notes"], "key": APP_KEY });
    let mut proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = app.begin(&Call::new("notes", "work", "lost")).await;
    server.works_on(&["lost"]).await;
    wait_for("The row of a running call", async || {
        (proxy.saved_calls().await.len() == 1).then_some(())
    })
    .await;
    proxy.sql(
        "create function refuse() returns trigger language plpgsql as
           $$ begin raise exception 'this row refuses its %', tg_op; end $$;
         create trigger refuses before update or delete on calls
           for each row execute function refuse()",
    );
    server.finish("lost").await;
    let end = call.end().await;
    assert!(end["result"]["content"].is_array(), "{end}");
    wait_for("The first try to remove the row", async || {
        let refused = proxy.logs().contains("this row refuses its DELETE");
        refused.then_some(())
    })
    .await;
    proxy.sql("drop trigger refuses on calls");

    proxy.ask_to_stop();
    proxy.stopped().await;

    assert_eq!(proxy.saved_calls().await, [] as [Value; 0]);
}

#[tokio::test]
async fn a_call_works_when_it_cant_be_saved() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    proxy.sql("alter table calls rename to gone");
    for _ in 0..2 {
        let answer = proxy.call(&send(&done())).await;
        assert!(answer.worked(), "{answer:?}");
    }
    wait_for("The line in the log", async || {
        proxy.logs().contains("2 calls are missing").then_some(())
    })
    .await;
    proxy.sql("alter table gone rename to calls");
    proxy.call(&send(&done())).await;
    let saved = proxy.ended_calls(1).await;
    assert_eq!(endings(&saved), [json!(["worked", null])]);
}

#[tokio::test]
async fn a_call_doesnt_wait_until_its_saved_but_a_stop_does() {
    let server = ScriptedServer::start().await;
    let mut proxy = server.proxy().await;
    let lock = proxy.lock("calls").await;
    let answer = timeout(Duration::from_secs(10), proxy.call(&send(&done())))
        .await
        .expect("the call waited for the database");
    assert!(answer.worked(), "{answer:?}");
    proxy.ask_to_stop();
    sleep(Duration::from_millis(300)).await;
    drop(lock);
    proxy.stopped().await;
    let saved = proxy.saved_calls().await;
    assert_eq!(endings(&saved), [json!(["worked", null])]);
}

#[tokio::test]
async fn a_stop_takes_two_seconds_at_most_when_the_database_hangs() {
    let server = ScriptedServer::start().await;
    let mut proxy = server.proxy().await;
    let _lock = proxy.lock("calls").await;
    assert!(proxy.call(&send(&done())).await.worked());
    let asked = Instant::now();
    proxy.ask_to_stop();
    proxy.stopped().await;
    assert!(asked.elapsed() < Duration::from_secs(2));
}
