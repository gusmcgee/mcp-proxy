mod finding;
mod made_up;
mod registering;
mod renewing;
mod signing_in;

use crate::common;

use axum::{
    Json, Router,
    extract::State,
    http::{
        StatusCode,
        header::{ACCEPT, LOCATION, WWW_AUTHENTICATE},
    },
    response::Redirect,
    routing::{get, post},
};
use backend::{
    forward,
    signin::oauth::{
        self, Answer, AuthServer, Client, Once, SecretIn, SignIn, Wrong, discover, exchange,
        register,
    },
    upstream::{self, Clients, Failure},
};
use common::*;
use reqwest::redirect::Policy;
use secrecy::ExposeSecret;
use serde::Deserialize;
use serde_json::json;
use std::{collections::HashMap, env, fs, path::PathBuf, sync::Arc};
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

#[derive(Deserialize)]
struct Scenario {
    server: String,
    context: Option<EnteredByHand>,
}

#[derive(Deserialize)]
struct EnteredByHand {
    client_id: String,
    client_secret: String,
    issuer: String,
}

async fn answer_of(once: &Once) -> Answer {
    let browser = reqwest::Client::builder()
        .redirect(Policy::none())
        .build()
        .unwrap();
    let page = browser.get(once.page()).send().await.unwrap();
    let back = url(page.headers()[LOCATION].to_str().unwrap());
    let said: HashMap<_, _> = back.query_pairs().into_owned().collect();
    assert_eq!(said["state"], once.state());
    let said = |name| said.get(name).cloned();
    Answer {
        code: said("code"),
        error: said("error"),
        issuer: said("iss"),
    }
}

async fn scopes_for_another_sign_in(
    clients: &Clients,
    server: &Url,
    now: &SignIn,
) -> Option<Vec<String>> {
    let call = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "test-tool", "arguments": {} },
    });
    let request = clients.for_server(server).post(server.clone());
    let request = request
        .bearer_auth(now.tokens.access.expose_secret())
        .header(ACCEPT, "application/json, text/event-stream")
        .json(&call);
    let answer = request.send().await.unwrap();
    if ![StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN].contains(&answer.status()) {
        return None;
    }
    let header = answer.headers()[WWW_AUTHENTICATE].to_str().unwrap();
    let scopes = header.split("scope=\"").nth(1).unwrap();
    let scopes = scopes.split('"').next().unwrap();
    Some(scopes.split(' ').map(Into::into).collect())
}

async fn use_server(
    State(clients): State<Arc<Clients>>,
    Json(scenario): Json<Scenario>,
) -> Result<(), (StatusCode, String)> {
    let failed = |why| (StatusCode::BAD_GATEWAY, why);
    let server = url(&scenario.server);
    let back = url("http://localhost:3000/callback");
    let mut asked = oauth::Asked::default();
    for _ in 0..2 {
        let sign_in = async {
            let found = discover(&clients, &server).await?.unwrap();
            let client = match &scenario.context {
                Some(by_hand) => Client {
                    issuer: by_hand.issuer.clone(),
                    id: by_hand.client_id.clone(),
                    secret: Some(by_hand.client_secret.as_str().into()),
                    registered: false,
                },
                None => register(&clients, &server, &found, &back).await?,
            };
            let once = Once::new(found, client, asked.clone(), back.clone())?;
            exchange(&clients, &server, &once, &answer_of(&once).await).await
        };
        let now = sign_in
            .await
            .map_err(|wrong| failed(format!("{wrong:?}")))?;
        let access = Some(&now.tokens.access);
        let tools = upstream::tools(clients.for_server(&server), server.as_str(), access).await;
        if let Err(failure) = tools {
            match failure {
                Failure::SignIn => continue,
                _ => return Err(failed("The access can't be used.".into())),
            }
        }
        match scopes_for_another_sign_in(&clients, &server, &now).await {
            Some(scopes) => asked.more = scopes,
            None => return Ok(()),
        }
    }
    Err(failed("The access is never enough.".into()))
}

#[tokio::test]
async fn the_official_client_tests_pass() {
    let computer = ThisComputer::reachable().await;
    let client = Router::new()
        .route("/", post(use_server))
        .with_state(Arc::new(computer.clients()));
    let port = answers_on("127.0.0.1", client).await;
    let answers_at = format!("http://127.0.0.1:{port}");
    tokio::task::spawn_blocking(move || official_client_tests(&answers_at))
        .await
        .unwrap();
}
