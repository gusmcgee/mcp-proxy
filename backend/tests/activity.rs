use crate::{
    common,
    prompts::{ScriptedServer, new_app},
};

use common::*;
use serde_json::{Value, json};

const TWO_CALLS: &str = "('search', 'worked', null), ('send', 'not_known', 'app_ended')";

fn insert(calls: &str) -> String {
    format!(
        "insert into calls (began_at, took_ms, ended_at, login, profile, app, tool, outcome, reason)
         select now() - interval '1 minute', 1500, clock_timestamp(), 'mail', 'Garden', 'Laptop', it.*
         from (values {calls}) as it (tool, outcome, reason)"
    )
}

async fn read(session: &Session, path: &str) -> Value {
    let reply = session.api("GET", path, &Value::Null).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    reply.message
}

fn tools(activity: &Value) -> Vec<&str> {
    let calls = activity["calls"].as_array().unwrap();
    let tools = calls.iter().map(|call| call["tool"].as_str().unwrap());
    tools.collect()
}

#[tokio::test]
async fn the_dashboard_gets_the_problems_or_every_call_that_ended() {
    let proxy = Proxy::start_empty().await;
    let me = proxy.signed_in().await;
    let empty = json!({ "calls": [], "has_older": false, "missing": 0, "newest_end": null });
    for path in ["/api/calls", "/api/calls?only_problems=true"] {
        assert_eq!(read(&me, path).await, empty);
    }
    proxy.sql(&insert(
        "('a', 'worked', null), ('b', 'not_done', null), ('c', 'asked', null), ('d', 'tool_error', null),
         ('e', 'not_known', 'app_ended'), ('f', 'stopped', null), ('running', null, null)",
    ));
    let all = read(&me, "/api/calls").await;
    assert_eq!(tools(&all), ["f", "e", "d", "c", "b", "a"]);
    let problems = read(&me, "/api/calls?only_problems=true").await;
    assert_eq!(tools(&problems), ["e", "b"]);
    let lost = &problems["calls"][0];
    let expected = json!({
        "id": lost["id"],
        "began_at": lost["began_at"],
        "took_ms": 1500,
        "login": "mail",
        "login_id": null,
        "profile": "Garden",
        "app": "Laptop",
        "tool": "e",
        "outcome": "not_known",
        "reason": "app_ended",
    });
    assert_eq!(*lost, expected);
    assert!(lost["began_at"].as_str().unwrap().ends_with('Z'), "{lost}");
}

#[tokio::test]
async fn a_long_list_comes_in_parts() {
    let proxy = Proxy::start_empty().await;
    let me = proxy.signed_in().await;
    proxy.sql(
        "insert into calls (began_at, ended_at, login, profile, app, tool, outcome)
         select now(), now(), 'mail', 'Garden', 'Laptop', n::text,
                case when n % 2 = 0 then 'not_known' else 'worked' end
         from generate_series(1, 400) as n",
    );
    for (filter, step) in [("", 1), ("&only_problems=true", 2)] {
        let mut expected = (1..=400).rev().step_by(step).map(|n| n.to_string());
        let mut before = String::new();
        for has_older in [true, step == 1, step == 1, false] {
            let part = read(&me, &format!("/api/calls?{before}{filter}")).await;
            let wanted: Vec<_> = expected.by_ref().take(100).collect();
            assert_eq!(tools(&part), wanted);
            assert_eq!(part["has_older"], has_older, "{before}{filter}");
            if !has_older {
                break;
            }
            before = format!("before={}", part["calls"][99]["id"]);
        }
        assert_eq!(expected.next(), None);
    }
}

#[tokio::test]
async fn the_dashboard_hears_how_many_problems_are_new() {
    let server = TestServer::open_and_working().await;
    let login = json!({ "label": "notes", "url": server.url(), "key": "" });
    let profile = json!({ "id": PROFILE, "logins": ["notes"], "key": APP_KEY });
    let mut proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    let me = proxy.signed_in().await;
    let news = async |since: &Value| {
        let since = since.as_str().map(|end| format!("?since={end}"));
        read(
            &me,
            &format!("/api/calls/news{}", since.unwrap_or_default()),
        )
        .await
    };
    let nothing = json!({ "newest_end": null, "problems": 0 });
    assert_eq!(news(&Value::Null).await, nothing);

    let app = old_app::OldApp::open(&proxy, APP_KEY).await;
    let mut running = app.begin(&Call::new("notes", "work", "silent")).await;
    server.works_on(&["silent"]).await;
    proxy.sql(&insert(TWO_CALLS));
    let first = news(&Value::Null).await;
    assert_eq!(first["problems"], 1);
    let seen = &read(&me, "/api/calls?only_problems=true").await["newest_end"];
    assert_eq!(first["newest_end"], *seen);
    assert_eq!(news(seen).await["problems"], 0);

    proxy.be_silent_for(241);
    running.end().await;
    proxy.ended_calls(3).await;
    let second = news(seen).await;
    assert_eq!(second["problems"], 1, "it began before the page was seen");
    assert_ne!(second["newest_end"], *seen);
    assert_eq!(news(&json!("nonsense")).await["problems"], 2);

    let seen = &second["newest_end"];
    let app = old_app::OldApp::open(&proxy, APP_KEY).await;
    let _killed = app.begin(&Call::new("notes", "work", "killed")).await;
    server.works_on(&["killed"]).await;
    wait_for("The row of a running call", async || {
        (proxy.saved_calls().await.len() == 4).then_some(())
    })
    .await;
    assert_eq!(news(seen).await["problems"], 0);
    proxy.kill_and_start_again().await;
    assert_eq!(news(seen).await["problems"], 1);
}

#[tokio::test]
async fn the_dashboard_hears_how_many_calls_are_missing() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let me = proxy.signed_in().await;
    proxy.sql("alter table calls rename to gone");
    let done = json!({ "resultType": "complete", "content": [] });
    for _ in 0..2 {
        new_app(
            &proxy,
            &Call::new("work", "send", &done.to_string()),
            json!({}),
        )
        .await;
    }
    wait_for("The line in the log", async || {
        proxy.logs().contains("2 calls are missing").then_some(())
    })
    .await;
    proxy.sql("alter table gone rename to calls");
    assert_eq!(read(&me, "/api/calls").await["missing"], 2);
}
