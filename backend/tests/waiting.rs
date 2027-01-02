use crate::{
    common,
    prompts::{ScriptedServer, asking_for},
};

use backend::{
    store::Credential,
    upstream::{Clients, tools},
};
use common::{old_app::OldApp, *};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, sink},
    net::TcpListener,
    time::{sleep, timeout},
};

const SAID_NOTHING: &str = "said nothing for four minutes, so it isn't known whether the call went through. \
                            Check that before you try again.";

async fn with_logins(servers: &[(&str, &TestServer)]) -> (Proxy, OldApp) {
    let logins = servers.iter();
    let logins =
        logins.map(|(label, server)| json!({ "label": label, "url": server.url(), "key": "" }));
    let labels: Vec<_> = servers.iter().map(|(label, _)| label).collect();
    let setup = json!({
        "logins": logins.collect::<Vec<_>>(),
        "profiles": [{ "id": PROFILE, "logins": labels, "key": APP_KEY }],
    });
    let proxy = Proxy::start_with(&setup).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    (proxy, app)
}

async fn the_proxy_looks_at_the_clock() {
    sleep(Duration::from_secs(2)).await;
}

fn is_silence_of(login: &str, answer: &Value) -> bool {
    answer["error"]["message"] == format!("The login {login:?} {SAID_NOTHING}")
}

fn finished(answer: &Value) -> bool {
    let text = answer["result"]["content"][0]["text"].as_str();
    text.is_some_and(|text| text.contains("finished"))
}

#[tokio::test]
async fn progress_keeps_a_call_going() {
    let server = TestServer::open_and_working().await;
    let (proxy, app) = with_logins(&[("notes", &server)]).await;
    let mut call = app.begin(&Call::new("notes", "work", "long")).await;
    server.works_on(&["long"]).await;

    for step in 1..=4 {
        proxy.be_silent_for(180);
        server.report("long", step).await;
        the_proxy_looks_at_the_clock().await;
    }

    server.finish("long").await;
    let answer = call.end().await;
    assert!(finished(&answer), "{answer}");
}

#[tokio::test]
async fn a_new_app_gets_progress_with_its_own_token() {
    for server in [
        TestServer::open_and_working().await,
        TestServer::old_that("refuses").await,
    ] {
        let (proxy, _) = with_logins(&[("notes", &server)]).await;
        let url = proxy.url();
        let call = tokio::spawn(async move {
            let key = format!("Bearer {APP_KEY}");
            let call = json!({
                "name": "notes__work",
                "arguments": { "text": "long" },
                "_meta": { "progressToken": "mine" },
            });
            Proxy::send_to(&url, &[("authorization", &key)], "tools/call", call).await
        });
        server.works_on(&["long"]).await;
        for step in [1, 2] {
            server.report("long", step).await;
            sleep(Duration::from_millis(500)).await;
        }
        server.finish("long").await;
        let reply = call.await.unwrap();
        assert!(finished(&reply.message), "{reply:?}");
        let messages = reply.text.lines().filter_map(|line| {
            let message: Value = serde_json::from_str(line.strip_prefix("data:")?).ok()?;
            let progress = &message["params"];
            (message["method"] == "notifications/progress")
                .then(|| json!([progress["progressToken"], progress["progress"]]))
        });
        let messages: Vec<_> = messages.collect();
        assert_eq!(messages, [json!(["mine", 1.0]), json!(["mine", 2.0])]);
    }
}

#[tokio::test]
async fn an_app_only_hears_progress_that_it_asked_for_and_that_goes_on() {
    let server = TestServer::open_and_working().await;
    let (_proxy, app) = with_logins(&[("notes", &server)]).await;
    let mut curious = app
        .begin_with_progress(&Call::new("notes", "work", "curious"))
        .await;
    let mut patient = app.begin(&Call::new("notes", "work", "patient")).await;
    server.works_on(&["curious", "patient"]).await;
    server.report("patient", 1).await;
    for step in [2, 1, 2, 3] {
        server.report("curious", step).await;
        sleep(Duration::from_millis(200)).await;
    }
    for text in ["curious", "patient"] {
        server.finish(text).await;
    }
    for step in [2.0, 3.0] {
        let heard = curious.hear().await;
        assert_eq!(heard["params"]["progress"], step, "{heard}");
    }
    for call in [&mut curious, &mut patient] {
        let answer = call.hear().await;
        assert!(finished(&answer), "{answer}");
    }
}

fn a_question() -> Value {
    let schema = json!({ "type": "object", "properties": {} });
    let form = json!({ "message": "Sure?", "requestedSchema": schema });
    asking_for(json!({ "sure": { "method": "elicitation/create", "params": form } }))
}

#[tokio::test]
async fn progress_goes_on_where_it_was_before_a_question() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut asks = a_question();
    asks["reports"] = json!([5]);
    let done = json!({ "resultType": "complete", "content": [], "reports": [5, 6] });
    let script = json!([asks, done]).to_string();
    server.hold("", "the answer");
    let mut call = app
        .begin_with_progress(&Call::new("work", "send", &script))
        .await;
    let heard = call.hear().await;
    assert_eq!(heard["params"]["progress"], 5.0, "{heard}");
    server.change_while_held("", "the answer", || ()).await;
    let question = call.question().await;
    server.hold("", "the answer");
    app.answer(&question, "accept").await;
    let heard = call.hear().await;
    assert_eq!(heard["params"]["progress"], 6.0, "{heard}");
    server.change_while_held("", "the answer", || ()).await;
    assert!(call.hear().await["result"].is_object());
}

#[tokio::test]
async fn progress_isnt_kept_for_an_app_that_doesnt_read() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let steps: Vec<_> = (0..46).collect();
    let script = json!({
        "resultType": "complete",
        "content": [],
        "reports": steps,
        "says": "x".repeat(1_000_000),
    });
    server.hold("", "report 30");
    let mut call = app
        .begin_with_progress(&Call::new("work", "send", &script.to_string()))
        .await;
    wait_for("An app that falls behind", async || {
        proxy.logs().contains("doesn't read").then_some(())
    })
    .await;
    server.change_while_held("", "report 30", || ()).await;
    assert_eq!(proxy.ended_calls(1).await[0]["outcome"], "worked");
    loop {
        let heard = call.hear().await;
        if heard.get("result").is_some() {
            break;
        }
        let step = heard["params"]["progress"].as_f64().unwrap();
        assert!(step < 30.0, "{step}");
    }
}

#[tokio::test]
async fn an_app_that_falls_behind_hears_later_progress() {
    let server = ScriptedServer::start().await;
    let proxy = server.proxy().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let steps: Vec<_> = (0..60).collect();
    let mut asks = a_question();
    asks["reports"] = json!(steps);
    asks["says"] = json!("x".repeat(1_000_000));
    let done = json!({ "resultType": "complete", "content": [], "reports": [100] });
    let script = json!([asks, done]).to_string();
    server.hold("", "the answer");
    let mut call = app
        .begin_with_progress(&Call::new("work", "send", &script))
        .await;
    wait_for("An app that falls behind", async || {
        proxy.logs().contains("doesn't read").then_some(())
    })
    .await;
    server.change_while_held("", "the answer", || ()).await;
    let question = loop {
        let heard = call.hear().await;
        if heard["method"] == "elicitation/create" {
            break heard;
        }
    };
    server.hold("", "the answer");
    app.answer(&question, "accept").await;
    assert_eq!(call.hear().await["params"]["progress"], 100.0);
    server.change_while_held("", "the answer", || ()).await;
}

#[tokio::test]
async fn an_old_app_that_loses_its_connection_has_cancelled_nothing() {
    let new = TestServer::open_and_working().await;
    let old = TestServer::old_that("refuses").await;
    let (proxy, app) = with_logins(&[("new", &new), ("old", &old)]).await;
    for (login, server) in [("new", &new), ("old", &old)] {
        let call = app.begin(&Call::new(login, "work", "goes on")).await;
        server.works_on(&["goes on"]).await;
        drop(call);
    }
    the_proxy_looks_at_the_clock().await;
    for server in [&new, &old] {
        assert_eq!(server.told_to_stop().await, [""; 0]);
        server.finish("goes on").await;
    }
    let saved = proxy.ended_calls(2).await;
    assert!(
        saved.iter().all(|call| call["outcome"] == "worked"),
        "{saved:?}"
    );
}

#[tokio::test]
async fn a_cancelled_call_on_a_hanging_server_gives_its_connection_back() {
    let new = TestServer::open_and_working().await;
    let old = TestServer::old_that("refuses").await;
    let (_proxy, app) = with_logins(&[("new", &new), ("old", &old)]).await;
    for (login, server) in [("new", &new), ("old", &old)] {
        let call = app.begin(&Call::new(login, "work", "cancelled")).await;
        server.works_on(&["cancelled"]).await;
        server.stop_answering().await;
        assert!(server.connections_of_others().await > 0);
        app.cancel(&call).await;
    }
    let kept_for_the_apps_next_call = 1;
    for (server, stay) in [(&new, 0), (&old, kept_for_the_apps_next_call)] {
        wait_for("The end of the call's connection", async || {
            (server.connections_of_others().await == stay).then_some(())
        })
        .await;
    }
}

#[tokio::test]
async fn progress_of_another_call_doesnt_count() {
    let server = TestServer::open_and_working().await;
    let (proxy, app) = with_logins(&[("notes", &server)]).await;
    let mut call = app.begin(&Call::new("notes", "work", "silent")).await;
    server.works_on(&["silent"]).await;

    proxy.be_silent_for(180);
    server.report_for_another_call("silent").await;
    the_proxy_looks_at_the_clock().await;
    proxy.be_silent_for(61);

    let answer = call.end().await;
    assert!(is_silence_of("notes", &answer), "{answer}");
}

#[tokio::test]
async fn setting_the_computers_time_ends_no_call() {
    let server = TestServer::open_and_working().await;
    let (proxy, app) = with_logins(&[("notes", &server)]).await;
    let mut call = app.begin(&Call::new("notes", "work", "short")).await;
    server.works_on(&["short"]).await;

    proxy.wait_an_hour();
    the_proxy_looks_at_the_clock().await;

    server.finish("short").await;
    let answer = call.end().await;
    assert!(finished(&answer), "{answer}");
}

async fn hears_of_a_cancellation(server: &TestServer) {
    wait_for("The cancellation", async || {
        let record = server.record().await;
        let mut methods = record.iter().filter_map(|it| it.method.as_deref());
        methods
            .any(|it| it == "notifications/cancelled")
            .then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_silent_call_is_stopped_at_its_server() {
    let new = TestServer::open_and_working().await;
    let old = TestServer::old_that("refuses").await;
    let (proxy, app) = with_logins(&[("new", &new), ("old", &old)]).await;
    let mut on_new = app.begin(&Call::new("new", "work", "silent")).await;
    let mut on_old = app.begin(&Call::new("old", "work", "silent")).await;
    new.works_on(&["silent"]).await;
    old.works_on(&["silent"]).await;

    proxy.be_silent_for(241);

    for (login, call, server) in [("new", &mut on_new, &new), ("old", &mut on_old, &old)] {
        let answer = call.end().await;
        assert!(is_silence_of(login, &answer), "{answer}");
        wait_for("The end of the work", async || {
            (server.told_to_stop().await == ["silent"]).then_some(())
        })
        .await;
    }
    hears_of_a_cancellation(&old).await;
}

#[tokio::test]
async fn a_stopped_call_is_cancelled_at_an_old_server() {
    let old = TestServer::old_that("refuses").await;
    let (_proxy, app) = with_logins(&[("old", &old)]).await;
    let call = app.begin(&Call::new("old", "work", "stopped")).await;
    old.works_on(&["stopped"]).await;
    app.cancel(&call).await;
    hears_of_a_cancellation(&old).await;
}

#[tokio::test]
async fn a_silent_call_has_its_server_looked_at_even_after_a_fresh_list() {
    let server = TestServer::open_and_working().await;
    let (proxy, app) = with_logins(&[("notes", &server)]).await;
    let mut call = app.begin(&Call::new("notes", "work", "silent")).await;
    server.works_on(&["silent"]).await;
    let before = server.lists_asked_for().await;
    let another_list = async |before: usize| {
        wait_for("Another list", async || {
            let lists = server.lists_asked_for().await;
            (lists > before).then_some(lists)
        })
        .await
    };

    proxy.be_silent_for(200);
    app.tools().await;
    let lists = another_list(before).await;
    proxy.be_silent_for(41);

    let answer = call.end().await;
    assert!(is_silence_of("notes", &answer), "{answer}");
    another_list(lists).await;
}

#[tokio::test]
async fn hanging_servers_keep_no_connection_after_four_minutes() {
    let new = TestServer::open_and_working().await;
    let old = TestServer::old_that("refuses").await;
    let (proxy, app) = with_logins(&[("new", &new), ("old", &old)]).await;
    let texts: Vec<_> = (0..10).map(|number| number.to_string()).collect();
    let texts: Vec<_> = texts.iter().map(String::as_str).collect();
    let mut calls = Vec::new();
    for login in ["new", "old"] {
        for text in &texts {
            calls.push(app.begin(&Call::new(login, "work", text)).await);
        }
    }
    for server in [&new, &old] {
        server.works_on(&texts).await;
        server.stop_answering().await;
        assert!(server.connections_of_others().await >= texts.len());
    }
    app.leave().await;
    drop(calls);

    proxy.be_silent_for(241);

    for server in [&new, &old] {
        wait_for("The end of all connections", async || {
            (server.connections_of_others().await == 0).then_some(())
        })
        .await;
    }
}

#[tokio::test]
async fn a_look_that_is_given_up_leaves_no_connection() {
    let only_headers = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\n\r\n";
    for beginning in ["", only_headers] {
        let server = TcpListener::bind((outside(), 0)).await.unwrap();
        let url = format!("http://{}/mcp", server.local_addr().unwrap());
        let (clients, url) = (Clients::new(None).unwrap(), url.parse().unwrap());
        let look = tools(&clients, &url, &Credential::Open, None);
        let hang = async {
            let (mut connection, _) = server.accept().await.unwrap();
            connection.read_u8().await.unwrap();
            connection.write_all(beginning.as_bytes()).await.unwrap();
            connection
        };
        let time = Duration::from_secs(1);
        let (given_up, mut connection) = tokio::join!(timeout(time, look), hang);
        assert!(given_up.is_err());

        let mut rest = sink();
        let end = tokio::io::copy(&mut connection, &mut rest);
        let ended = timeout(Duration::from_secs(5), end).await;
        assert!(ended.is_ok(), "still open after {beginning:?}");
    }
}
