use crate::common;

use axum::{
    Router,
    extract::ConnectInfo,
    http::{Method, StatusCode},
    routing::get,
};
use backend::{
    store::{Credential, Login},
    upstream::{self, Clients},
};
use common::*;
use serde_json::json;
use std::{future::pending, net::SocketAddr, time::Duration};
use tokio::{
    join,
    net::TcpListener,
    time::{Instant, sleep},
};
use url::Url;

#[tokio::test]
async fn a_server_on_localhost_works_like_any_other() {
    let locked = TestServer::on_this_computer(true).await;
    let open = TestServer::on_this_computer(false).await;
    let setup = json!({
        "logins": [{ "label": "work", "url": locked.url(), "key": key_of("work") }],
        "profiles": [{ "id": PROFILE, "logins": ["work"], "key": APP_KEY }],
    });
    let proxy = Proxy::start_with(&setup).await;
    let me = proxy.signed_in().await;
    let by_number = open.url().replace("localhost", "127.0.0.1");
    let notes = json!({ "url": by_number, "name": "notes", "note": "", "profiles": [PROFILE] });
    let added = me.api("POST", "/api/logins", &notes).await;
    assert_eq!(added.status, 201, "{added:?}");
    let logins = me.api("GET", "/api/logins", &json!(null)).await;
    let mut logins = logins.message.as_array().unwrap().iter();
    let notes = logins.find(|it| it["name"] == "notes").unwrap();
    assert_eq!(notes["server"], open.url().replace("/mcp", ""));

    for (login, server, account) in [("work", &locked, "work"), ("notes", &open, "open")] {
        let call = Call::new(login, "search", "invoice");
        let reply = proxy.call(&call).await;
        assert!(reply.worked(), "{login}: {reply:?}");
        let calls = server.calls().await;
        let accounts: Vec<_> = calls.iter().map(|call| call.account.as_deref()).collect();
        assert_eq!(accounts, [Some(account)]);

        server.go_down();
        let port = server.address().strip_prefix("localhost:").unwrap();
        let nothing_answers = format!(
            "Nothing answers at localhost:{port}. Check that the server is running, and that it listens on 127.0.0.1 \
             and not only on [::1]."
        );
        let reply = proxy.call(&call).await;
        let state = format!(
            "Its state is in the dashboard, at {}/logins.",
            proxy.dashboard()
        );
        let message = format!(
            "The server of the login {login:?} can't be reached. {nothing_answers} {state}"
        );
        assert_eq!(reply.message["error"]["message"], message, "{reply:?}");
        assert!(proxy.holds("exists (select from logins where problem = 'no_answer')"));
        let again =
            json!({ "url": server.url(), "name": "again", "note": "", "profiles": [PROFILE] });
        let refused = me.api("POST", "/api/logins", &again).await;
        assert_eq!(refused.message["error"], nothing_answers, "{refused:?}");

        server.come_back();
        let reply = proxy.call(&call).await;
        assert!(reply.worked(), "{login}: {reply:?}");
        assert!(proxy.holds("not exists (select from logins where problem is not null)"));
    }
}

#[tokio::test]
async fn a_forwarder_that_is_gone_isnt_blamed_on_the_server() {
    let server = TestServer::on_this_computer(false).await;
    let setup = json!({
        "logins": [{ "label": "notes", "url": server.url(), "key": "" }],
        "profiles": [{ "id": PROFILE, "logins": ["notes"], "key": APP_KEY }],
    });
    let mut proxy = Proxy::start_with(&setup).await;
    let call = Call::new("notes", "search", "invoice");
    assert!(proxy.call(&call).await.worked());
    let me = proxy.signed_in().await;
    let add = json!({ "url": server.url(), "name": "again", "note": "", "profiles": [PROFILE] });

    proxy.stop_forwarder().await;
    let its_gone =
        "The proxy's part for localhost isn't running. `docker compose ps --all` shows it.";
    let said = why(&proxy.call(&call).await);
    assert!(said.contains("\"notes\" can't be reached"), "{said}");
    assert!(said.contains(its_gone), "{said}");
    let shown = me.api("GET", "/api/logins", &json!(null)).await;
    let notes = &shown.message[0];
    assert_eq!(notes["problem"], "no_answer", "{notes}");
    assert_eq!(notes["reason"], "forwarder_gone", "{notes}");
    let refused = me.api("POST", "/api/logins", &add).await;
    assert_eq!(refused.message["error"], its_gone, "{refused:?}");

    proxy.start_forwarder().await;
    assert!(proxy.call(&call).await.worked());
}

fn why(reply: &Reply) -> String {
    let message = reply.message["error"]["message"].as_str();
    message.unwrap_or_default().to_owned()
}

#[tokio::test]
async fn no_connection_to_localhost_is_used_twice() {
    let forwarder = Forwarder::start().await;
    let clients = Clients::new(Some(forwarder.socket.clone())).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked_from = async |ConnectInfo(address): ConnectInfo<SocketAddr>| address.to_string();
    let server = Router::new()
        .route("/", get(asked_from))
        .into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async { axum::serve(listener, server).await });

    let url = Url::parse(&format!("http://localhost:{port}/")).unwrap();
    let ask = async || {
        let client = clients.for_server(&url).unwrap();
        let answer = client.get(url.clone()).send().await.unwrap();
        answer.text().await.unwrap()
    };
    assert_ne!(ask().await, ask().await);
}

#[tokio::test]
async fn a_server_on_localhost_that_answers_502_itself_isnt_called_silent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let from_another_gateway = [("proxy-status", "gateway; error=connection_refused")];
    let server =
        Router::new().fallback(async move || (StatusCode::BAD_GATEWAY, from_another_gateway));
    tokio::spawn(async { axum::serve(listener, server).await });
    let setup = json!({
        "logins": [{ "label": "work", "url": url, "key": key_of("work") }],
        "profiles": [{ "id": PROFILE, "logins": ["work"], "key": APP_KEY }],
    });
    let proxy = Proxy::start_with(&setup).await;

    let reply = proxy.call(&Call::new("work", "search", "invoice")).await;
    let message = "No single login has a tool called \"work__search\". \
                   The server of the login \"work\" answers with an error (502).";
    let said = reply.message["error"]["message"].as_str().unwrap();
    assert!(said.starts_with(message), "{reply:?}");
    assert!(!said.contains("Nothing answers"), "{reply:?}");

    let again = json!({ "url": url, "name": "again", "note": "", "profiles": [PROFILE] });
    let me = proxy.signed_in().await;
    let refused = me.api("POST", "/api/logins", &again).await;
    let message = "This server answers with an error of its own (502). Try again when it works.";
    assert_eq!(refused.message["error"], message, "{refused:?}");
}

#[tokio::test]
async fn finding_out_if_anything_is_there_takes_no_extra_time() {
    let forwarder = Forwarder::start().await;
    let clients = Clients::new(Some(forwarder.socket.clone())).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let url: Url = url.parse().unwrap();
    let slow_then_silent = async |method: Method| {
        if method == Method::HEAD {
            pending::<()>().await;
        }
        sleep(Duration::from_secs(3)).await;
        StatusCode::BAD_GATEWAY
    };
    let server = Router::new().fallback(slow_then_silent);
    tokio::spawn(async { axum::serve(listener, server).await });
    let login = Login {
        id: 1,
        label: "work".into(),
        url: url.clone(),
        note: String::new(),
        credential: Credential::Open,
        tools_read: true,
        access_version: 0,
        speaks: None,
    };

    let started = Instant::now();
    let (listed, connected) = join!(
        upstream::tools(&clients, &url, &Credential::Open, None),
        upstream::connect_for_one_call(&clients, &login),
    );
    assert!(listed.is_err());
    assert!(connected.is_err());
    let took = started.elapsed();
    assert!(took < Duration::from_secs(11), "{took:?}");
}
