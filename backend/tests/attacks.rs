//! Attacks on our own sign-in.

mod common;

use common::*;
use futures_util::future::join_all;
use serde_json::{Value, json};

async fn start(server: &TestServer, ids: &[&str]) -> (Proxy, Session) {
    let logins: Vec<_> = ids
        .iter()
        .map(|id| json!({ "label": id, "url": server.url(), "key": key_of(id) }))
        .collect();
    let profiles: Vec<_> = ids
        .iter()
        .map(|id| json!({ "id": id, "logins": [id], "key": key_of(&format!("app-{id}")) }))
        .collect();
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": profiles })).await;
    let me = proxy.signed_in().await;
    (proxy, me)
}

/// The query, with some fields changed, or taken away with None.
fn with(query: &str, changes: &[(&str, Option<&str>)]) -> String {
    let mut fields: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    for (name, value) in changes {
        fields.retain(|(key, _)| key != name);
        fields.extend(value.map(|value| ((*name).to_owned(), value.to_owned())));
    }
    let fields: Vec<_> = fields.iter().map(|(a, b)| (&**a, &**b)).collect();
    form(&fields)
}

async fn refused_everywhere(me: &Session, query: &str) {
    let answer = json!({ "query": query, "approve": true });
    let decline = json!({ "query": query, "approve": false });
    for reply in [
        me.api("GET", &format!("/api/approval?{query}"), &Value::Null)
            .await,
        me.api("POST", "/api/approval", &answer).await,
        me.api("POST", "/api/approval", &decline).await,
    ] {
        assert_eq!(reply.status, 422, "{query}: {reply:?}");
        assert!(reply.message["go"].is_null());
    }
}

#[tokio::test]
async fn only_this_computer_gets_a_code() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    // Each app says that the address is its own.
    for address in [
        "http://localhost.evil.test/callback",
        "http://localhost.evil.test:80/callback",
        "http://localhost@evil.test/callback",
        "http://localhost:80@evil.test/callback",
        "http://localhost:80@evil.test:80/callback",
        "http://localhost:@evil.test/callback",
        "http://localhost%2eevil.test:1/callback",
        "http://localhost%00.evil.test:1/callback",
        "http://x@localhost:1/callback",
        "http://:x@127.0.0.1:1/callback",
        "http://localhost.:1/callback",
        "http://127.0.0.1:65536/callback",
        "http://127.0.0.1:-1/callback",
        "http://127.0.0.1.evil.test:1/callback",
        "http://127.0.0.2:1/callback",
        "http://0.0.0.0:1/callback",
        "http://[::ffff:127.0.0.1]:1/callback",
        "http://[::]:1/callback",
        "http://192.0.2.1:1/callback",
        "http://evil.test:1/callback",
        "http://evil.test/http://localhost:1/callback",
        "http://localhost:1/callback#x",
        "http://localhost:1#@evil.test/callback",
        "//localhost:1/callback",
        "https://localhost:1/callback",
        "javascript:alert(1)//http://localhost:1/callback",
        "data:text/html,http://localhost:1/callback",
        "",
        "/callback",
    ] {
        let app = SmallApp::forged(&json!({ "client_name": "App", "redirect_uris": [address] }));
        let query = with(&app.ask(&url).query, &[("redirect_uri", Some(address))]);
        refused_everywhere(&me, &query).await;
    }
    // Odd ways to write this computer. The browser gets the plain one, so it can't read it another way.
    for (address, plain) in [
        (
            "http://localhost:1/@evil.test/callback",
            "http://localhost:1/@evil.test/callback",
        ),
        (
            "http://localhost:1\\@evil.test/callback",
            "http://localhost:1/@evil.test/callback",
        ),
        (
            "http://localhost:1/x/../callback",
            "http://localhost:1/callback",
        ),
        (
            "http://localhost:1/callback\r\nLocation: x",
            "http://localhost:1/callbackLocation:%20x",
        ),
        (
            "http://loc\talhost:1/callback",
            "http://localhost:1/callback",
        ),
        (
            "http://%6cocalhost:1/callback",
            "http://localhost:1/callback",
        ),
        ("HTTP://LOCALHOST:1/callback", "http://localhost:1/callback"),
        (
            "http:\\\\localhost:1/callback",
            "http://localhost:1/callback",
        ),
        ("http:localhost:1/callback", "http://localhost:1/callback"),
        ("http://127.1:01/callback", "http://127.0.0.1:1/callback"),
        ("http://0x7f000001/callback", "http://127.0.0.1/callback"),
        ("http://127.0.0.1:/callback", "http://127.0.0.1/callback"),
    ] {
        let app = SmallApp::forged(&json!({ "client_name": "App", "redirect_uris": [address] }));
        let asking = app.ask(&url);
        let query = with(&asking.query, &[("redirect_uri", Some(address))]);
        let shown = me
            .api("GET", &format!("/api/approval?{query}"), &Value::Null)
            .await;
        assert_eq!(shown.message["returns_to"], plain, "{address}: {shown:?}");
        let back = me.answer(&Asking { query, ..asking }, false).await;
        assert!(
            back.as_str().starts_with(&format!("{plain}?error=")),
            "{back}"
        );
    }

    let app = SmallApp::register(&proxy, "Codex").await;
    let query = app.ask(&url).query;
    for id in [
        "",
        "x",
        "e30",
        "e30=",
        "bnVsbA",
        "https://claude.ai/oauth/claude-code-client-metadata",
        &app.id[1..],
        &format!("{}=", app.id),
        &"A".repeat(5000),
    ] {
        refused_everywhere(&me, &with(&query, &[("client_id", Some(id))])).await;
    }
    refused_everywhere(&me, &with(&query, &[("redirect_uri", None)])).await;
    // A field that's there twice.
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        for other in ["x", &*value] {
            refused_everywhere(&me, &format!("{query}&{}", form(&[(&name, other)]))).await;
            refused_everywhere(&me, &format!("{}&{query}", form(&[(&name, other)]))).await;
        }
    }
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    // The same request with addresses as the real apps have them. What the app says can't add anything to the answer.
    let state = "x&code=theirs#a?b=\r\n%00é \"<";
    for address in [
        "http://127.0.0.1:1/callback",
        "http://127.0.0.1:65535/callback",
    ] {
        let asking = app.ask(&proxy.profile_url("a"));
        let changes = [("redirect_uri", Some(address)), ("state", Some(state))];
        let query = with(&asking.query, &changes);
        let back = me.answer(&Asking { query, ..asking }, true).await;
        assert!(
            back.as_str().starts_with(&format!("{address}?code=")),
            "{back}"
        );
        let names: Vec<_> = back
            .query_pairs()
            .map(|(name, _)| name.into_owned())
            .collect();
        assert_eq!(names, ["code", "state", "iss"]);
        assert_eq!(parameter(&back, "state").unwrap(), state);
        assert_eq!(back.fragment(), None);
    }
}

#[tokio::test]
async fn only_i_can_approve() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let asking = SmallApp::register(&proxy, "Codex")
        .await
        .ask(&proxy.profile_url("a"));
    let body = json!({ "query": asking.query, "approve": true });
    // Without a sign-in, and with one from another page's origin or from none.
    let reply = proxy.api("POST", "/api/approval", &body).await;
    assert_eq!(reply.status, 401, "{reply:?}");
    let shown = proxy
        .api(
            "GET",
            &format!("/api/approval?{}", asking.query),
            &Value::Null,
        )
        .await;
    assert_eq!(shown.status, 401, "{shown:?}");
    let api = proxy.dashboard_api();
    let public = proxy.profile_url("a").replace("/p/a/mcp", "");
    for origin in [None, Some("http://evil.test"), Some("null"), Some(&*public)] {
        for kind in [
            "application/json",
            "text/plain",
            "application/x-www-form-urlencoded",
        ] {
            let mut request = reqwest::Client::new()
                .post(format!("{api}/api/approval"))
                .header("cookie", format!("__Host-session={}", me.cookie))
                .header("content-type", kind)
                .body(body.to_string());
            if let Some(origin) = origin {
                request = request.header("origin", origin);
            }
            let reply = request.send().await.unwrap();
            assert_eq!(reply.status(), 403, "{origin:?} {kind}");
        }
    }
    // The address for apps doesn't have the approval at all.
    let reply = proxy.read("/api/approval").await;
    assert_eq!(reply.status, 404, "{reply:?}");
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    // Approved many times at once, it's approved once.
    let answers = join_all((0..12).map(|_| me.api("POST", "/api/approval", &body))).await;
    let worked = answers.iter().filter(|it| it.status == 200).count();
    let refused = answers.iter().filter(|it| it.status == 422).count();
    assert_eq!((worked, refused), (1, 11), "{answers:?}");
    assert_eq!(me.apps("a").await.len(), 1);
}

/// Registering refuses a name of only spaces, so an ID that an app made up can't have one either.
#[tokio::test]
async fn an_app_without_a_visible_name_isnt_shown() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let mut shown = Vec::new();
    for name in ["   "] {
        let details = json!({ "client_name": name, "redirect_uris": [RETURNS_TO] });
        let registered = proxy.register(&details).await.status.as_u16();
        let asking = SmallApp::forged(&details).ask(&proxy.profile_url("a"));
        let path = format!("/api/approval?{}", asking.query);
        let asked = me.api("GET", &path, &Value::Null).await.status.as_u16();
        if asked != 422 {
            shown.push((name, registered, asked));
        }
    }
    assert_eq!(shown, []);
}
