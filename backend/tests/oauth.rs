mod finding;
mod made_up;
mod registering;

use crate::common;

use axum::{Router, extract::State, http::StatusCode, response::Redirect, routing::get};
use backend::{
    signin::oauth::{AuthServer, Client, SecretIn, Wrong, discover, register},
    upstream::Clients,
};
use common::*;
use std::sync::Arc;
use tokio::net::TcpListener;
use url::Url;

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

async fn answers_on(address: &str, server: Router) -> u16 {
    let listener = TcpListener::bind((address, 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async { axum::serve(listener, server).await.unwrap() });
    port
}

#[tokio::test]
async fn only_servers_on_localhost_are_reached_through_the_forwarder() {
    let forwarder = Forwarder::start().await;
    let clients = Clients::new(Some(forwarder.socket.clone())).unwrap();
    let only_here = Router::new().route("/", get(async || "here"));
    let port = answers_on("127.0.0.1", only_here).await;
    for host in ["localhost", "127.0.0.1", "[::1]"] {
        let server = url(&format!("http://{host}:{port}/"));
        for client in [
            clients.for_server(&server).unwrap(),
            clients.for_sign_in(&server, &server).await.unwrap(),
        ] {
            let answer = client.get(server.clone()).send().await.unwrap();
            assert_eq!(answer.text().await.unwrap(), "here", "{server}");
        }
    }

    let outside = outside().to_string();
    let elsewhere = Router::new().route("/", get(async || "elsewhere"));
    let port = answers_on(&outside, elsewhere).await;
    let server = url(&format!("http://{outside}:{port}/"));
    for client in [
        clients.for_server(&server).unwrap(),
        clients.for_sign_in(&server, &server).await.unwrap(),
    ] {
        let answer = client.get(server.clone()).send().await.unwrap();
        assert_eq!(answer.text().await.unwrap(), "elsewhere");
    }
}

#[tokio::test]
async fn no_redirect_is_followed_while_signing_in() {
    let forwarder = Forwarder::start().await;
    let clients = Clients::new(Some(forwarder.socket.clone())).unwrap();
    let on_the_internet = url("https://203.0.113.1/mcp");
    let also_on_the_internet = url("https://203.0.113.2/");
    for (address, host) in [
        ("127.0.0.1", "127.0.0.1".to_owned()),
        (&outside().to_string(), outside().to_string()),
    ] {
        let moved = Router::new()
            .route("/", get(async || Redirect::temporary("/new")))
            .route("/new", get(async || "new"));
        let port = answers_on(address, moved).await;
        let server = url(&format!("http://{host}:{port}/"));
        for (signs_in_to, at) in [
            (server.clone(), server.clone()),
            (on_the_internet.clone(), also_on_the_internet.clone()),
        ] {
            let client = clients.for_sign_in(&signs_in_to, &at).await.unwrap();
            let answer = client.get(server.clone()).send().await.unwrap();
            assert_eq!(answer.status(), 307, "{signs_in_to} to {server}");
        }
        let answer = clients.for_server(&server).unwrap().get(server.clone());
        assert_eq!(answer.send().await.unwrap().text().await.unwrap(), "new");
    }
}
