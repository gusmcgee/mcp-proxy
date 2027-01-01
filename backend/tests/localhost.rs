use crate::common;

use axum::{Router, extract::ConnectInfo, routing::get};
use backend::upstream::Clients;
use common::*;
use serde_json::json;
use std::net::SocketAddr;
use tokio::net::TcpListener;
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
    let notes = json!({ "url": open.url(), "name": "notes", "profile": PROFILE });
    let added = me.api("POST", "/api/servers", &notes).await;
    assert_eq!(added.status, 201, "{added:?}");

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
        let message =
            format!("The server of the login {login:?} can't be reached. {nothing_answers}");
        assert_eq!(reply.message["error"]["message"], message, "{reply:?}");
        let again = json!({ "url": server.url(), "name": "again", "profile": PROFILE });
        let refused = me.api("POST", "/api/servers", &again).await;
        assert_eq!(refused.message["error"], nothing_answers, "{refused:?}");

        server.come_back();
        let reply = proxy.call(&call).await;
        assert!(reply.worked(), "{login}: {reply:?}");
    }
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
