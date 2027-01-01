use super::{made_up::*, *};
use axum::http::Method;
use secrecy::ExposeSecret;
use serde_json::{Value, json};

const BACK: &str = "http://localhost:8800/signed-in";

async fn register_at(at: &MadeUp, back: &str) -> Result<Client, Wrong> {
    let found = at.found().await;
    at.asked();
    register(&at.clients, &at.server(), &found, &url(back)).await
}

#[tokio::test]
async fn the_app_registers_as_what_it_is() {
    let at = MadeUp::start().await;
    at.says("/register", &json!({ "client_id": at.own("app") }));
    for (back, kind) in [
        (BACK, "native"),
        ("http://127.0.0.1:8800/signed-in", "native"),
        ("http://[::1]:8800/signed-in", "native"),
        ("https://proxy.example.com/signed-in", "web"),
    ] {
        let client = register_at(&at, back).await.unwrap();
        assert_eq!(
            (client.id.as_str(), client.issuer),
            (&*at.own("app"), at.here.clone())
        );
        assert!(client.secret.is_none() && client.registered);
        let asked = at.asked().pop().unwrap();
        assert_eq!(
            (asked.method, asked.path.as_str()),
            (Method::POST, "/register")
        );
        for header in ["content-type", "accept"] {
            assert_eq!(asked.headers[header], "application/json");
        }
        let expected = json!({
            "client_name": "MCP Trunk",
            "redirect_uris": [back],
            "application_type": kind,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none",
        });
        assert_eq!(
            serde_json::from_str::<Value>(&asked.body).unwrap(),
            expected
        );
    }
}

#[tokio::test]
async fn a_server_that_wants_secrets_gives_one() {
    let at = MadeUp::start().await;
    for (ways, asked_for) in [
        (
            json!(["client_secret_basic", "client_secret_post"]),
            "client_secret_basic",
        ),
        (json!(["client_secret_post"]), "client_secret_post"),
    ] {
        let mut page = at.about_sign_in();
        page["token_endpoint_auth_methods_supported"] = ways;
        at.says(OAUTH, &page);
        at.says(
            "/register",
            &json!({ "client_id": "app", "client_secret": at.key("secret") }),
        );
        let client = register_at(&at, BACK).await.unwrap();
        assert!(!format!("{client:?}").contains("made-up-key"));
        assert_eq!(client.secret.unwrap().expose_secret(), at.key("secret"));
        let body: Value = serde_json::from_str(&at.asked().pop().unwrap().body).unwrap();
        assert_eq!(body["token_endpoint_auth_method"], asked_for);
    }
    for no_secret in [
        json!({ "client_id": "app", "client_secret": "" }),
        json!({
            "client_id": "app",
            "client_secret": at.key("secret"),
            "token_endpoint_auth_method": "none",
        }),
    ] {
        at.says("/register", &no_secret);
        let client = register_at(&at, BACK).await.unwrap();
        assert!(client.secret.is_none(), "{no_secret}");
    }
}

#[tokio::test]
async fn it_registers_only_where_the_server_may_lead() {
    let at = MadeUp::start().await;
    at.says("/register", &json!({ "client_id": at.own("app") }));
    let (server, back) = (url("https://203.0.113.1/mcp"), url(BACK));
    let found = at.found().await;
    at.asked();
    let registered = register(&at.clients, &server, &found, &back).await;
    assert!(matches!(registered, Err(Wrong::Unusable(_))));
    assert!(at.asked().is_empty());
}

#[tokio::test]
async fn a_refused_registration_says_so() {
    let at = MadeUp::start().await;
    for (status, page) in [
        (
            400,
            "{\"error\":\"invalid_client_metadata\",\"client_id\":\"app\"}",
        ),
        (403, "<p>No"),
        (201, "{}"),
        (201, "{\"client_id\":\"\"}"),
        (201, "{\"client_id\":7}"),
        (307, ""),
    ] {
        at.answers("/register", status, page);
        let refused = register_at(&at, BACK).await;
        assert!(
            matches!(refused, Err(Wrong::Unusable(_))),
            "{status} {page}"
        );
    }
    for status in [429, 502] {
        at.answers("/register", status, "{}");
        assert_eq!(register_at(&at, BACK).await.unwrap_err(), Wrong::NoAnswer);
    }
    let mut page = at.about_sign_in();
    page["registration_endpoint"] = Value::Null;
    at.says(OAUTH, &page);
    assert!(matches!(
        register_at(&at, BACK).await,
        Err(Wrong::Unusable(_))
    ));
    assert!(at.asked().is_empty());
}
