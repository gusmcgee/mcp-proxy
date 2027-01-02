use super::{made_up::*, *};
use axum::http::Method;
use backend::signin::oauth::Asked as Wanted;
use secrecy::ExposeSecret;
use serde_json::{Value, json};

const BACK: &str = "http://localhost:8800/signed-in";

async fn register_at(at: &MadeUp, back: &str) -> Result<Client, Wrong> {
    let found = at.found().await;
    at.asked();
    register(
        &at.clients,
        &at.server(),
        &found,
        &Wanted::default(),
        &url(back),
    )
    .await
}

fn scope_in(asked: &Asked) -> Option<String> {
    let body: Value = serde_json::from_str(&asked.body).unwrap();
    body.get("scope")
        .map(|scope| scope.as_str().unwrap().to_owned())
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
            "scope": format!("{} {}", at.own("read"), at.own("send")),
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
            "client_secret_post",
        ),
        (json!(["client_secret_basic"]), "client_secret_basic"),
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
async fn a_registered_secret_is_sent_as_the_answer_says() {
    let at = MadeUp::start().await;
    at.says("/token", &signing_in::tokens(&at));
    let (basic, post) = ("client_secret_basic", "client_secret_post");
    for (published, answered, in_header) in [
        (json!(null), json!(post), false),
        (json!([basic]), json!(post), false),
        (json!([post]), json!(basic), true),
        (json!([basic, post]), json!(basic), true),
        (json!([post]), json!(null), false),
        (json!([basic]), json!("something_new"), true),
    ] {
        let mut page = at.about_sign_in();
        page["token_endpoint_auth_methods_supported"] = published.clone();
        at.says(OAUTH, &page);
        let answer = json!({
            "client_id": "app",
            "client_secret": at.key("secret"),
            "token_endpoint_auth_method": answered,
        });
        at.says("/register", &answer);
        let client = register_at(&at, BACK).await.unwrap();
        let once = Once::new(at.found().await, client, Wanted::default(), url(BACK)).unwrap();
        at.asked();
        signing_in::signed_in(&at, &once).await.unwrap();
        let asked = at.asked().pop().unwrap();
        let is_in_header = asked.headers.contains_key("authorization");
        let is_in_form = asked.body.contains("client_secret=");
        assert_eq!(
            (is_in_header, is_in_form),
            (in_header, !in_header),
            "{published} {answered}"
        );
    }
}

#[tokio::test]
async fn it_registers_only_where_the_server_may_lead() {
    let at = MadeUp::start().await;
    at.says("/register", &json!({ "client_id": at.own("app") }));
    let (server, back) = (url("https://203.0.113.1/mcp"), url(BACK));
    let found = at.found().await;
    at.asked();
    let registered = register(&at.clients, &server, &found, &Wanted::default(), &back).await;
    assert!(matches!(registered, Err(Wrong::Unusable(_))));
    assert!(at.asked().is_empty());
}

#[tokio::test]
async fn it_registers_with_the_scopes_that_the_page_is_asked_for() {
    let at = MadeUp::start().await;
    at.says("/register", &json!({ "client_id": at.own("app") }));
    let found = AuthServer {
        also: vec!["openid".into()],
        ..at.found().await
    };
    at.asked();
    let asked = Wanted {
        scopes: vec![at.own("typed")],
        more: vec![at.own("given")],
        untried: vec![at.own("needed")],
        ..Wanted::default()
    };
    let back = url(BACK);
    let client = register(&at.clients, &at.server(), &found, &asked, &back).await;
    let named = scope_in(&at.asked().pop().unwrap());
    let expected = ["typed", "given", "needed"].map(|name| at.own(name));
    assert_eq!(named, Some(format!("{} openid", expected.join(" "))));
    let page = Once::new(found, client.unwrap(), asked, back)
        .unwrap()
        .page();
    assert_eq!(common::parameter(&page, "scope"), named);
}

#[tokio::test]
async fn only_a_refusal_of_scopes_is_followed_by_a_try_without_them() {
    let at = MadeUp::start().await;
    let both = format!("{} {}", at.own("read"), at.own("send"));
    for (status, page, tries) in [
        (400, "{\"error\":\"invalid_client_metadata\"}", 2),
        (403, "<p>No", 2),
        (201, "{}", 1),
        (201, "{\"client_id\":\"app\"}", 1),
        (429, "{}", 1),
        (500, "{}", 1),
    ] {
        at.answers("/register", status, page);
        let _ = register_at(&at, BACK).await;
        let named: Vec<_> = at.asked().iter().map(scope_in).collect();
        assert_eq!(named, [Some(both.clone()), None][..tries], "{status}");
    }
    let mut page = at.about_server();
    page["scopes_supported"] = json!([]);
    at.says(&at.about(), &page);
    at.answers("/register", 400, "{}");
    let _ = register_at(&at, BACK).await;
    let named: Vec<_> = at.asked().iter().map(scope_in).collect();
    assert_eq!(named, [None]);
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
