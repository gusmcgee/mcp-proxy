use crate::common;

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
    let record = old.record().await;
    let mut methods = record.iter().filter_map(|it| it.method.as_deref());
    assert!(
        methods.any(|it| it == "notifications/cancelled"),
        "{record:?}"
    );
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
