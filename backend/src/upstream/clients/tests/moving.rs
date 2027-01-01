use super::*;
use crate::signin::oauth::{
    Answer, Asked, Once, SignIn, Wrong, discover, exchange, register, renew,
};
use axum::{
    Router,
    extract::{Request, State},
    http::header::WWW_AUTHENTICATE,
    response::{IntoResponse, Response},
};
use serde_json::json;
use std::{collections::BTreeSet, process::Command, sync::Mutex};
use tokio::net::TcpListener;

const NAMED: &str = "/named";
const NAME: &str = "mcp.example";

fn docker(arguments: &[&str]) -> Result<String, String> {
    let done = Command::new("docker").args(arguments).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap().trim().to_owned();
    if done.status.success() {
        Ok(text(done.stdout))
    } else {
        Err(text(done.stderr))
    }
}

struct Network {
    name: String,
    own_address: IpAddr,
}

impl Network {
    fn on_the_internet() -> Self {
        let mut random = fastrand::Rng::new();
        (0..10)
            .find_map(|_| {
                let start = random.u8(0..32) * 8;
                let own_address = format!("198.51.100.{}", start + 1);
                Self::start(&[
                    &format!("--subnet=198.51.100.{start}/29"),
                    &format!("--gateway={own_address}"),
                ])
                .ok()
            })
            .expect("no part of 198.51.100.0/24 is free")
    }

    fn at_home() -> Self {
        Self::start(&[]).unwrap()
    }

    fn start(options: &[&str]) -> Result<Self, String> {
        let name = format!("mcp-proxy-test-{:016x}", fastrand::u64(..));
        docker(&[&["network", "create"], options, &[&name]].concat())?;
        let gateway = "--format={{(index .IPAM.Config 0).Gateway}}";
        let own_address = docker(&["network", "inspect", gateway, &name])?;
        Ok(Self {
            own_address: own_address.parse().unwrap(),
            name,
        })
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        let _ = docker(&["network", "rm", &self.name]);
    }
}

type Asks = Arc<Mutex<Vec<String>>>;

async fn answer(
    State((port, signs_in, asked)): State<(u16, bool, Asks)>,
    request: Request,
) -> Response {
    let path = request.uri().path().to_owned();
    asked.lock().unwrap().push(path.clone());
    let named = format!("http://{NAME}:{port}{NAMED}");
    let page = match path.as_str() {
        "/mcp" => {
            let about = format!("Bearer resource_metadata=\"{NAMED}/about\"");
            let about = if signs_in { about } else { "Bearer".into() };
            return (StatusCode::UNAUTHORIZED, [(WWW_AUTHENTICATE, about)]).into_response();
        }
        _ if !signs_in => return StatusCode::NOT_FOUND.into_response(),
        "/named/about" | "/.well-known/oauth-protected-resource/mcp" => json!({
            "resource": format!("http://{NAME}:{port}/mcp"),
            "authorization_servers": [named],
        }),
        "/.well-known/oauth-authorization-server/named" => json!({
            "issuer": named,
            "authorization_endpoint": format!("{named}/authorize"),
            "token_endpoint": format!("{named}/token"),
            "registration_endpoint": format!("{named}/register"),
            "userinfo_endpoint": format!("{named}/who"),
            "code_challenge_methods_supported": ["S256"],
            "scopes_supported": ["openid", "email"],
        }),
        "/named/register" => json!({ "client_id": "made-up" }),
        "/named/token" => json!({
            "access_token": "made-up-key",
            "refresh_token": "made-up-key",
            "token_type": "Bearer",
        }),
        "/named/who" => json!({ "sub": "1", "email": "me@example.com" }),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    page.to_string().into_response()
}

async fn answers_at(address: IpAddr, port: u16, signs_in: bool) -> (u16, Asks) {
    let listener = TcpListener::bind((address, port)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = Asks::default();
    let site = Router::new()
        .fallback(answer)
        .with_state((port, signs_in, asked.clone()));
    tokio::spawn(async { axum::serve(listener, site).await.unwrap() });
    (port, asked)
}

fn moves(next: impl Fn() -> Vec<IpAddr> + Send + Sync + 'static) -> Clients {
    let look_up: LookUp = Arc::new(move |name| {
        assert_eq!(name, NAME);
        let found = next().into_iter().map(|ip| (ip, 0).into()).collect();
        Box::pin(ready(Ok(found)))
    });
    Clients::with_names(None, look_up).unwrap()
}

async fn sign_in(clients: &Clients, port: u16) -> Result<Option<SignIn>, Wrong> {
    let server = url(&format!("http://{NAME}:{port}/mcp"));
    let back = url("http://localhost:3000/signed-in");
    let Some(found) = discover(clients, &server).await? else {
        return Ok(None);
    };
    let client = register(clients, &server, &found, &back).await?;
    let asked = Asked {
        scopes: vec!["openid".into()],
        ..Asked::default()
    };
    let once = Once::new(found, client, asked, back)?;
    let answer = Answer {
        code: Some("made-up".into()),
        error: None,
        issuer: None,
    };
    exchange(clients, &server, &once, &answer).await.map(Some)
}

fn shows_an_account(signed_in: &Result<Option<SignIn>, Wrong>) -> bool {
    matches!(
        signed_in,
        Ok(Some(SignIn {
            account: Some(_),
            ..
        }))
    )
}

#[tokio::test]
async fn a_server_on_the_internet_leads_nowhere_at_home_when_its_name_moves() {
    let (internet, home) = (Network::on_the_internet(), Network::at_home());
    let [there, here] = [&internet, &home].map(|network| network.own_address);
    let (port, _) = answers_at(there, 0, true).await;
    let (_, asked_at_home) = answers_at(here, port, false).await;

    let has_both = moves(move || vec![there, here]);
    let signed_in = sign_in(&has_both, port).await;
    assert!(shows_an_account(&signed_in), "{signed_in:?}");
    let saved = signed_in.unwrap().unwrap();
    let server = url(&format!("http://{NAME}:{port}/mcp"));

    let mut random = random();
    for _ in 0..100 {
        let often = random.f64();
        let moving = Mutex::new(random.fork());
        let clients = moves(move || {
            let mut random = moving.lock().unwrap();
            match random.u8(..4) {
                0 => vec![here, there],
                _ if random.f64() < often => vec![here],
                _ => vec![there],
            }
        });
        if let Ok(Some(signed_in)) = sign_in(&clients, port).await {
            let _ = renew(&clients, &server, &signed_in).await;
        }
        let _ = renew(&clients, &server, &saved).await;
    }
    let asked = asked_at_home.lock().unwrap();
    assert!(!asked.is_empty(), "the name never led home");
    let named: BTreeSet<_> = asked.iter().filter(|path| path.contains(NAMED)).collect();
    assert!(named.is_empty(), "the server sent the proxy to {named:?}");
}

#[tokio::test]
async fn a_server_at_home_can_move_there_while_you_sign_in() {
    let networks = [Network::at_home(), Network::at_home()];
    let places = [0, 1].map(|one: usize| networks[one].own_address);
    let (port, _) = answers_at(places[0], 0, true).await;
    answers_at(places[1], port, true).await;
    let looked_up = AtomicUsize::new(0);
    let clients = moves(move || vec![places[looked_up.fetch_add(1, SeqCst) / 2 % 2]]);
    let signed_in = sign_in(&clients, port).await;
    assert!(shows_an_account(&signed_in), "{signed_in:?}");
    let server = url(&format!("http://{NAME}:{port}/mcp"));
    let mut signed_in = signed_in.unwrap().unwrap();
    let renewed = renew(&clients, &server, &signed_in).await;
    assert!(renewed.is_ok(), "{renewed:?}");

    signed_in.server.answered_at_home = false;
    let renewed = renew(&clients, &server, &signed_in).await;
    assert!(renewed.is_ok(), "saved before the app kept it: {renewed:?}");

    signed_in.server.issuer = "http://other.example".into();
    let renewed = renew(&clients, &server, &signed_in).await;
    assert!(matches!(renewed, Err(Wrong::Unusable(_))), "{renewed:?}");
}
