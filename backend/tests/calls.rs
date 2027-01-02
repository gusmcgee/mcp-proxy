use crate::{
    common,
    problems::MoodyServer,
    prompts::{ScriptedServer, asking_for, new_app},
};

use common::{old_app::OldApp, *};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tokio::time::{sleep, timeout};

const NOT_KNOWN: &str =
    "it isn't known whether the call went through. Check that before you try again.";

fn endings(calls: &[Value]) -> Vec<Value> {
    calls.iter().map(|call| call["outcome"].clone()).collect()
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
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let failed = json!({ "resultType": "complete", "content": [], "isError": true });
    let nonsense = json!({ "resultType": "something else" });
    for end in [done(), failed, question("Sure?"), nonsense] {
        new_app(&proxy, &send(&end), json!({})).await;
    }
    let saved = proxy.ended_calls(4).await;
    let expected = ["worked", "tool_error", "asked", "not_known"];
    assert_eq!(endings(&saved), expected);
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
    let saved = proxy.ended_calls(2).await;
    assert_eq!(endings(&saved), ["not_known", "not_known"]);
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
    assert_eq!(endings(&saved), ["worked"]);
}

#[tokio::test]
async fn a_call_cancelled_during_its_question_is_saved_as_stopped() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = app.begin(&send(&json!([question("Sure?"), done()]))).await;
    call.question().await;
    app.cancel(&call).await;
    let saved = proxy.ended_calls(1).await;
    assert_eq!(endings(&saved), ["stopped"]);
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
    let saved = proxy.saved_calls().await;
    assert_eq!(endings(&saved), ["not_known", "worked"]);
    assert_eq!(saved[0]["reason"], "app_ended");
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
    assert_eq!(endings(&saved), ["worked"]);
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
    assert_eq!(endings(&saved), ["worked"]);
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
