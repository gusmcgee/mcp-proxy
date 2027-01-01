mod finding;
mod made_up;
mod registering;

use crate::common;

use axum::{Router, extract::State, http::StatusCode, response::Redirect, routing::get};
use backend::{
    forward,
    signin::oauth::{AuthServer, Client, SecretIn, Wrong, discover, register},
    upstream::Clients,
};
use common::*;
use std::{env, fs, path::PathBuf, sync::Arc};
use tokio::{
    net::{TcpListener, UnixStream},
    task::JoinHandle,
};
use url::Url;

struct ThisComputer {
    socket: PathBuf,
    forwarder: JoinHandle<()>,
}

impl ThisComputer {
    async fn reachable() -> Self {
        let socket = env::temp_dir().join(format!("mcp-proxy-sign-in-{:x}", fastrand::u64(..)));
        let listens_at = socket.clone();
        let forwarder = tokio::spawn(async move { forward::run(&listens_at).await.unwrap() });
        wait_for("The forwarder", async || {
            UnixStream::connect(&socket).await.ok()
        })
        .await;
        Self { socket, forwarder }
    }

    fn clients(&self) -> Clients {
        Clients::new(Some(self.socket.clone())).unwrap()
    }
}

impl Drop for ThisComputer {
    fn drop(&mut self) {
        self.forwarder.abort();
        fs::remove_file(&self.socket).unwrap();
    }
}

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
    let computer = ThisComputer::reachable().await;
    let clients = computer.clients();
    let only_here = Router::new().route("/", get(async || "here"));
    let port = answers_on("127.0.0.1", only_here).await;
    for host in ["localhost", "127.0.0.1", "[::1]"] {
        let server = url(&format!("http://{host}:{port}/"));
        for client in [
            clients.for_server(&server),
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
        clients.for_server(&server),
        clients.for_sign_in(&server, &server).await.unwrap(),
    ] {
        let answer = client.get(server.clone()).send().await.unwrap();
        assert_eq!(answer.text().await.unwrap(), "elsewhere");
    }
}

#[tokio::test]
async fn no_redirect_is_followed_while_signing_in() {
    let computer = ThisComputer::reachable().await;
    let clients = computer.clients();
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
        let answer = clients.for_server(&server).get(server.clone());
        assert_eq!(answer.send().await.unwrap().text().await.unwrap(), "new");
    }
}
