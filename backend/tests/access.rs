//! What apps get when they sign in through the browser, tried with a small made-up app.

mod common;

use common::*;
use serde_json::{Value, json};

/// A proxy with these profiles, and me on its dashboard. Each has a login of the same name, with its own account on the server.
async fn start(server: &TestServer, profiles: &[&str]) -> (Proxy, Session) {
    let login = |id| json!({ "label": id, "url": server.url(), "key": key_of(id) });
    let profile = |id| json!({ "id": id, "logins": [id], "key": key_of(&format!("app-{id}")) });
    let logins: Vec<_> = profiles.iter().map(|id| login(*id)).collect();
    let profiles: Vec<_> = profiles.iter().map(|id| profile(*id)).collect();
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": profiles })).await;
    let me = proxy.signed_in().await;
    (proxy, me)
}

#[tokio::test]
async fn an_app_finds_out_where_to_sign_in() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, _) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let public = url.strip_suffix("/p/a/mcp").unwrap();
    let path = "/.well-known/oauth-protected-resource/p/a/mcp";
    let profile = proxy.read(path).await.message;
    assert_eq!(profile["resource"], url);
    assert_eq!(profile["authorization_servers"], json!([public]));
    let path = "/.well-known/oauth-authorization-server";
    let sign_in = proxy.read(path).await.message;
    let approval = format!("{public}/oauth/authorize");
    assert_eq!(sign_in["issuer"], public);
    assert_eq!(sign_in["authorization_endpoint"], approval);
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    let query = "state=%0d%0a%22&redirect_uri=http://evil.test/@";
    let page = client.build().unwrap().get(format!("{approval}?{query}"));
    let page = page.send().await.unwrap();
    let expected = format!("{}/approve?{query}", proxy.dashboard());
    assert_eq!(page.headers()["location"], expected);
    assert_eq!(
        sign_in["registration_endpoint"],
        format!("{public}/oauth/register")
    );
    // Without this, Codex refuses a page on another port.
    let supported = "authorization_response_iss_parameter_supported";
    assert_eq!(sign_in[supported], true);
}

#[tokio::test]
async fn only_a_whole_request_is_shown() {
    let server = TestServer::start(&["garden", "kitchen"]).await;
    let (proxy, me) = start(&server, &["garden", "kitchen"]).await;
    let url = proxy.profile_url("garden");
    let app = SmallApp::register(&proxy, "Small <b>app</b>").await;
    let asking = app.ask(&url);
    let show = async |query: &str| {
        let path = format!("/api/approval?{query}");
        me.api("GET", &path, &Value::Null).await
    };
    let whole = show(&asking.query).await;
    assert_eq!(whole.status, 200, "{whole:?}");
    let expected = json!({
        "app": "Small <b>app</b>",
        "profile": "garden",
        "servers": ["garden"],
        "returns_to": RETURNS_TO,
    });
    assert_eq!(whole.message, expected);

    let fields: Vec<(String, String)> = url::form_urlencoded::parse(asking.query.as_bytes())
        .into_owned()
        .collect();
    let changed = |name: &str, value: Option<&str>| {
        let others = fields.iter().filter(|(key, _)| key != name);
        let mut left: Vec<_> = others.map(|(key, value)| (&**key, &**value)).collect();
        left.extend(value.map(|value| (name, value)));
        form(&left)
    };
    let unknown = proxy.profile_url("cellar");
    let public = url.strip_suffix("/p/garden/mcp").unwrap();
    let elsewhere = url.replace("localhost", "machine.example");
    let longer = format!("{url}/more");
    let mut wrong = vec![
        String::new(),
        "%00%ff=&&&=".to_owned(),
        format!("{}&{}", asking.query, form(&[("resource", &url)])),
        changed("redirect_uri", Some("http://127.0.0.1:9/elsewhere")),
        changed("redirect_uri", Some("https://machine.example/back")),
        changed("redirect_uri", Some(&format!("{RETURNS_TO}\0"))),
        changed("client_id", Some("nobody")),
        changed("client_id", Some("no\0body")),
        // It doesn't go and look at an address that a stranger can choose.
        changed("client_id", Some(&format!("{public}/health"))),
        changed("client_id", Some("https://machine.example/app.json")),
        changed("code_challenge_method", Some("plain")),
        changed("scope", Some("everything")),
    ];
    for resource in [&unknown, public, &elsewhere, &longer, "garden", "\0"] {
        wrong.push(changed("resource", Some(resource)));
    }
    for name in ["resource", "client_id", "code_challenge", "response_type"] {
        wrong.push(changed(name, None));
    }
    for query in wrong {
        let answer = json!({ "query": query, "approve": true });
        for reply in [
            show(&query.replace('\0', "%00")).await,
            me.api("POST", "/api/approval", &answer).await,
        ] {
            assert_eq!(reply.status, 422, "{query}: {reply:?}");
            assert!(reply.message["error"].is_string(), "{query}: {reply:?}");
            for name in ["garden", "kitchen"] {
                assert!(!reply.text.contains(name), "{query}: {reply:?}");
            }
        }
    }

    // Approved once, it's used up. That stops a page that's loaded again.
    me.approve(&asking).await;
    let answer = json!({ "query": asking.query, "approve": true });
    assert_eq!(show(&asking.query).await.status, 422);
    let again = me.api("POST", "/api/approval", &answer).await;
    assert_eq!(again.status, 422, "{again:?}");
    assert_eq!(me.apps("garden").await.len(), 1);
    assert_eq!(me.apps("kitchen").await.len(), 0);
}

#[tokio::test]
async fn any_app_on_this_computer_can_register() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    // Also the website of an app and its own kind of link. It learns that these don't count.
    let mut details = registration("  Any app  ");
    details["redirect_uris"] = json!([
        "https://app.example/back",
        "app://back",
        1,
        "http://localhost/one",
        "http://127.0.0.1:1234/two?x=y",
        "http://[::1]:5/",
    ]);
    details["grant_types"] = json!(["authorization_code", "refresh_token"]);
    details["token_endpoint_auth_method"] = json!("client_secret_post");
    details["scope"] = json!("everything");
    let reply = proxy.register(&details).await;
    assert_eq!(reply.status, 201, "{reply:?}");
    let on_this_computer = [
        "http://localhost/one",
        "http://127.0.0.1:1234/two?x=y",
        "http://[::1]:5/",
    ];
    assert_eq!(reply.message["client_name"], "Any app");
    assert_eq!(reply.message["redirect_uris"], json!(on_this_computer));
    assert_eq!(
        reply.message["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(reply.message["token_endpoint_auth_method"], "none");
    assert!(reply.message.get("client_secret").is_none());
    let app = SmallApp {
        id: reply.message["client_id"].as_str().unwrap().to_owned(),
    };

    // Each time it may take another free port, but nothing else may differ.
    let ask = |back: &str| {
        let asking = app.ask(&url);
        let query = asking.query.replace(
            &form(&[("redirect_uri", RETURNS_TO)]),
            &form(&[("redirect_uri", back)]),
        );
        Asking { query, ..asking }
    };
    for (back, start) in [
        (
            "http://localhost:4567/one",
            "http://localhost:4567/one?code=",
        ),
        (
            "http://127.0.0.1:1/two?x=y",
            "http://127.0.0.1:1/two?x=y&code=",
        ),
        ("http://[::1]:65535/", "http://[::1]:65535/?code="),
        ("http://[::1]:65535", "http://[::1]:65535/?code="),
    ] {
        let asking = ask(back);
        let shown = me
            .api(
                "GET",
                &format!("/api/approval?{}", asking.query),
                &Value::Null,
            )
            .await;
        assert_eq!(shown.message["app"], "Any app");
        assert!(
            start.starts_with(shown.message["returns_to"].as_str().unwrap()),
            "{shown:?}"
        );
        let went = me.answer(&asking, true).await;
        assert!(went.as_str().starts_with(start), "{went}");
    }
    for back in [
        "http://localhost:1/two?x=y",
        "http://127.0.0.1:1/one",
        "http://127.0.0.1:1/two",
        "http://127.0.0.1:1/two?x=z",
        "http://localhost:1/one/",
        "https://app.example/back",
        "app://back",
    ] {
        let shown = me
            .api(
                "GET",
                &format!("/api/approval?{}", ask(back).query),
                &Value::Null,
            )
            .await;
        assert_eq!(shown.status, 422, "{back}: {shown:?}");
    }

    // A name is optional. Two apps with the same details are the same app.
    let mut nameless = registration("x");
    nameless.as_object_mut().unwrap().remove("client_name");
    let reply = proxy.register(&nameless).await;
    assert_eq!(reply.message["client_name"], "An app without a name");
}

#[tokio::test]
async fn only_harmless_apps_can_register() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let name = "é".repeat(200);
    let app = SmallApp::register(&proxy, &name).await;
    me.approve(&app.ask(&url)).await;
    assert_eq!(me.apps("a").await[0]["name"], name);

    let with =
        |name: &str, addresses: Value| json!({ "client_name": name, "redirect_uris": addresses });
    let long: Vec<_> = (0..200)
        .map(|at| format!("http://localhost/{at}/callback"))
        .collect();
    let (metadata, address) = ("invalid_client_metadata", "invalid_redirect_uri");
    for (details, error) in [
        (with(&"é".repeat(201), json!([RETURNS_TO])), metadata),
        (with("", json!([RETURNS_TO])), metadata),
        (with("App\u{0}", json!([RETURNS_TO])), metadata),
        (with("App\nTrusted by you", json!([RETURNS_TO])), metadata),
        (with("App", json!(long)), metadata),
        (with("App", json!([])), address),
        (with("App", json!(RETURNS_TO)), address),
        (with("App", json!(["javascript:alert(1)"])), address),
        (
            with("App", json!(["data:text/html,<script>alert(1)</script>"])),
            address,
        ),
        (with("App", json!(["file:///etc/hosts"])), address),
        (
            with("App", json!(["https://machine.example/back"])),
            address,
        ),
        (json!([]), address),
        (json!("x"), address),
    ] {
        let reply = proxy.register(&details).await;
        assert_eq!(reply.status, 400, "{details}: {reply:?}");
        assert_eq!(reply.message["error"], error, "{details}");
        // Making up an ID with it is no way around.
        let asking = SmallApp::forged(&details).ask(&url);
        let shown = me
            .api(
                "GET",
                &format!("/api/approval?{}", asking.query),
                &Value::Null,
            )
            .await;
        assert_eq!(shown.status, 422, "{details}: {shown:?}");
    }
    let mut huge = registration("App");
    huge["software_statement"] = json!("x".repeat(100_000));
    assert!(proxy.register(&huge).await.status.is_client_error());
}

#[tokio::test]
async fn declining_gives_nothing() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let asking = app.ask(&proxy.profile_url("a"));
    let back = me.answer(&asking, false).await;
    assert!(back.as_str().starts_with(RETURNS_TO), "{back}");
    let issuer = proxy.profile_url("a").replace("/p/a/mcp", "");
    for (name, expected) in [
        ("error", Some("access_denied")),
        ("state", Some("made-up-state")),
        ("iss", Some(&*issuer)),
        ("code", None),
    ] {
        assert_eq!(parameter(&back, name).as_deref(), expected, "{name}");
    }
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    // Approving sends the same things back, and a code.
    let back = me.answer(&app.ask(&proxy.profile_url("a")), true).await;
    assert_eq!(parameter(&back, "state").unwrap(), "made-up-state");
    assert_eq!(parameter(&back, "iss").unwrap(), issuer);
    assert_eq!(parameter(&back, "error"), None);
    assert_eq!(me.apps("a").await.len(), 1);
}
