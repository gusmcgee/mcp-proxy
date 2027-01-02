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
use std::{collections::BTreeSet, sync::Mutex};
use tokio::net::TcpListener;

const NAMED: &str = "/named";
const NAME: &str = "mcp.example";
const SERVER: &str = "http://mcp.example/mcp";
const BACK: &str = "http://localhost:3000/signed-in";

type Asks = Arc<Mutex<Vec<String>>>;

async fn answer(State((signs_in, asked)): State<(bool, Asks)>, request: Request) -> Response {
    let path = request.uri().path().to_owned();
    asked.lock().unwrap().push(path.clone());
    let named = format!("http://{NAME}{NAMED}");
    let page = match path.as_str() {
        "/mcp" => {
            let about = format!("Bearer resource_metadata=\"{NAMED}/about\"");
            let about = if signs_in { about } else { "Bearer".into() };
            return (StatusCode::UNAUTHORIZED, [(WWW_AUTHENTICATE, about)]).into_response();
        }
        _ if !signs_in => return StatusCode::NOT_FOUND.into_response(),
        "/named/about" | "/.well-known/oauth-protected-resource/mcp" => json!({
            "resource": SERVER,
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

async fn site(signs_in: bool) -> (SocketAddr, Asks) {
    let listener = TcpListener::bind((own_address_in_the_network(), 0)).await;
    let listener = listener.unwrap();
    let address = listener.local_addr().unwrap();
    let asked = Asks::default();
    let site = Router::new()
        .fallback(answer)
        .with_state((signs_in, asked.clone()));
    tokio::spawn(async { axum::serve(listener, site).await.unwrap() });
    (address, asked)
}

fn moves(
    on_the_internet: Option<SocketAddr>,
    next: impl Fn() -> Vec<SocketAddr> + Send + Sync + 'static,
) -> Clients {
    let look_up: LookUp = Arc::new(move |name| {
        assert_eq!(name, NAME);
        Box::pin(ready(Ok(next())))
    });
    let place_of: PlaceOf = Arc::new(move |address| match on_the_internet {
        Some(there) if there == address => Place::Internet,
        _ => Place::HomeNetwork,
    });
    Clients::with_names(None, look_up, place_of).unwrap()
}

async fn sign_in(clients: &Clients) -> Result<Option<SignIn>, Wrong> {
    let (server, back) = (url(SERVER), url(BACK));
    let Some(found) = discover(clients, &server).await? else {
        return Ok(None);
    };
    let asked = Asked {
        scopes: vec!["openid".into()],
        ..Asked::default()
    };
    let client = register(clients, &server, &found, &asked, &back).await?;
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
    let (there, _) = site(true).await;
    let (here, asked_at_home) = site(false).await;

    let has_both = moves(Some(there), move || vec![there, here]);
    let signed_in = sign_in(&has_both).await;
    assert!(shows_an_account(&signed_in), "{signed_in:?}");
    let saved = signed_in.unwrap().unwrap();
    let server = url(SERVER);

    let mut random = random();
    for _ in 0..100 {
        let often = random.f64();
        let moving = Mutex::new(random.fork());
        let clients = moves(Some(there), move || {
            let mut random = moving.lock().unwrap();
            match random.u8(..4) {
                0 => vec![here, there],
                _ if random.f64() < often => vec![here],
                _ => vec![there],
            }
        });
        if let Ok(Some(signed_in)) = sign_in(&clients).await {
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
    let places = [site(true).await.0, site(true).await.0];
    let looked_up = AtomicUsize::new(0);
    let clients = moves(None, move || {
        vec![places[looked_up.fetch_add(1, SeqCst) / 2 % 2]]
    });
    let signed_in = sign_in(&clients).await;
    assert!(shows_an_account(&signed_in), "{signed_in:?}");
    let server = url(SERVER);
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
