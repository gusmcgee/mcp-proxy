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

async fn status(url: &str, token: &str) -> u16 {
    Proxy::list_tools(url, token).await.status.as_u16()
}

fn refused(reply: &Reply) -> bool {
    reply.status == 400 && reply.message["error"] == "invalid_grant"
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

/// The error of a refused swap.
fn error(reply: &Reply) -> String {
    assert_eq!(reply.status, 400, "{reply:?}");
    assert!(!reply.text.contains("access_token"), "{reply:?}");
    reply.message["error"].as_str().unwrap().to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_code_used_twice_at_once() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    for round in 0..40 {
        let asking = app.ask(&url);
        let code = me.approve(&asking).await;
        let count = if round % 2 == 0 { 2 } else { 12 };
        let tries = (0..count).map(|_| app.swap(&proxy, &code, &asking.verifier));
        let replies = join_all(tries).await;
        let won: Vec<_> = replies.iter().filter(|it| it.status == 200).collect();
        assert_eq!(won.len(), 1, "round {round}: {replies:?}");
        for lost in replies.iter().filter(|it| it.status != 200) {
            assert_eq!(error(lost), "invalid_grant");
        }
        let token = won[0].message["access_token"].as_str().unwrap();
        assert_eq!(status(&url, token).await, 401, "round {round}");
    }
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    // One after the other, much later. Another access isn't touched.
    let kept = app.sign_in(&proxy, &me, &url).await;
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let first = Tokens::from(&app.swap(&proxy, &code, &asking.verifier).await);
    assert_eq!(status(&url, &first.access).await, 200);
    proxy.wait(1800);
    assert_eq!(status(&url, &first.access).await, 200);
    let again = app.swap(&proxy, &code, &asking.verifier).await;
    assert_eq!(error(&again), "invalid_grant");
    assert_eq!(status(&url, &first.access).await, 401);
    assert_eq!(status(&url, &kept.access).await, 200);
}

#[tokio::test]
async fn the_proof_is_needed() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let asking = app.ask(&url);
    let challenge = pkce_challenge(&asking.verifier);
    for (method, value) in [
        (Some("plain"), Some(&*challenge)),
        (None, Some(&*challenge)),
        (Some("s256"), Some(&*challenge)),
        (Some(""), Some(&*challenge)),
        (Some("S256"), None),
        (Some("S256"), Some("")),
        (Some("S256"), Some("abc")),
        (Some("S256"), Some(&*format!("{challenge}="))),
        (Some("S256"), Some(&*format!("{}+", &challenge[1..]))),
        (Some("S256"), Some(&*format!("{}\n", &challenge[1..]))),
        (Some("S256"), Some(&*"x".repeat(5000))),
    ] {
        let changes = [("code_challenge_method", method), ("code_challenge", value)];
        refused_everywhere(&me, &with(&asking.query, &changes)).await;
    }

    let code = me.approve(&asking).await;
    let fields = [
        ("grant_type", "authorization_code"),
        ("client_id", &*app.id),
        ("redirect_uri", RETURNS_TO),
        ("code", &*code),
        ("resource", &*url),
    ];
    assert_eq!(error(&proxy.token(&fields).await), "invalid_request");
    let upper = asking.verifier.to_uppercase();
    let padded = format!("{} ", asking.verifier);
    for verifier in [&*challenge, &*upper, &*padded, &asking.verifier[..42]] {
        let reply = app.swap(&proxy, &code, verifier).await;
        assert_eq!(error(&reply), "invalid_grant", "{verifier}");
    }
    // None of these used it up.
    let reply = app.swap(&proxy, &code, &asking.verifier).await;
    assert_eq!(reply.status, 200, "{reply:?}");

    // The example of RFC 7636, and characters that Claude Code uses.
    for (verifier, challenge) in [
        (
            "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".to_owned(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".to_owned(),
        ),
        (
            "a.b_c-d~".repeat(16),
            pkce_challenge(&"a.b_c-d~".repeat(16)),
        ),
    ] {
        let query = with(
            &app.ask(&url).query,
            &[("code_challenge", Some(&challenge))],
        );
        let asking = Asking { query, verifier };
        let code = me.approve(&asking).await;
        let reply = app.swap(&proxy, &code, &asking.verifier).await;
        assert_eq!(reply.status, 200, "{reply:?}");
    }
}

#[tokio::test]
async fn a_code_is_only_for_what_was_approved() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let (a, b) = (proxy.profile_url("a"), proxy.profile_url("b"));
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let other = SmallApp::register(&proxy, "Codex").await.id;
    let asking = app.ask(&a);
    let code = me.approve(&asking).await;
    let right = [
        ("grant_type", "authorization_code"),
        ("client_id", &*app.id),
        ("redirect_uri", RETURNS_TO),
        ("code", &*code),
        ("code_verifier", &*asking.verifier),
        ("resource", &*a),
    ];
    let changed = |name: &str, value: &str| {
        let mut fields = right.map(|(key, value)| (key.to_owned(), value.to_owned()));
        let field = fields.iter_mut().find(|(key, _)| key == name).unwrap();
        field.1 = value.to_owned();
        fields
    };
    let missing = proxy.profile_url("nobody");
    let slash = format!("{a}/");
    let quoted = format!("{a}\0");
    for (name, value) in [
        ("client_id", &*other),
        ("client_id", ""),
        ("client_id", "Claude Code"),
        ("client_id", "\0"),
        ("redirect_uri", "http://127.0.0.1:10/callback"),
        ("redirect_uri", "http://localhost:9/callback"),
        ("redirect_uri", "http://127.0.0.1:9/callback/"),
        ("redirect_uri", "\0"),
        ("resource", &*b),
        ("resource", &*missing),
        ("resource", &*slash),
        ("resource", &*quoted),
        ("resource", "a"),
        ("code", ""),
        ("code", "\0"),
        ("code", &*asking.verifier),
        ("grant_type", "password"),
        ("grant_type", "client_credentials"),
        ("grant_type", ""),
        ("grant_type", "refresh_token"),
    ] {
        let fields = changed(name, value);
        let fields: Vec<_> = fields.iter().map(|(a, b)| (&**a, &**b)).collect();
        error(&proxy.token(&fields).await);
    }
    // The same field twice, with the right value in either place, or both times.
    for (name, value) in right {
        for other in ["x", value] {
            for place in [0, right.len()] {
                let mut fields = right.to_vec();
                fields.insert(place, (name, other));
                assert_eq!(error(&proxy.token(&fields).await), "invalid_request");
            }
        }
    }
    let reply = proxy.token(&right).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let token = reply.message["access_token"].as_str().unwrap();
    assert_eq!(status(&a, token).await, 200);
    assert_eq!(status(&b, token).await, 401);
    // Neither is any good in the other's place.
    assert_eq!(status(&a, &code).await, 401);
    assert_eq!(status(&a, &asking.verifier).await, 401);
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

#[tokio::test]
async fn the_token_address_takes_only_forms_from_apps() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let public = url.replace("/p/a/mcp", "");
    let app = SmallApp::register(&proxy, "Codex").await;
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let fields = form(&[
        ("grant_type", "authorization_code"),
        ("client_id", &app.id),
        ("redirect_uri", RETURNS_TO),
        ("code", &code),
        ("code_verifier", &asking.verifier),
    ]);
    let address = format!("{public}/oauth/token");
    let client = reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap();
    let kind = ("content-type", "application/x-www-form-urlencoded");
    let query = format!("{address}?{fields}");
    let tries = [
        client.get(&query),
        client.post(&query).header(kind.0, kind.1),
        client.post(&address).body(fields.clone()),
        client
            .post(&address)
            .header("content-type", "text/plain")
            .body(fields.clone()),
        client
            .post(&address)
            .header(kind.0, kind.1)
            .header("origin", "http://evil.test")
            .body(fields.clone()),
        client
            .post(&address)
            .header(kind.0, kind.1)
            .header("host", "evil.test")
            .body(fields.clone()),
        client
            .post(&address)
            .header(kind.0, kind.1)
            .body(format!("{fields}&{}", "x".repeat(3_000_000))),
        client
            .post(&address)
            .header(kind.0, kind.1)
            .body(vec![0xff, 0xfe, b'=', 0]),
    ];
    for (at, request) in tries.into_iter().enumerate() {
        // It hangs up on the huge one, before all of it is sent.
        match request.send().await {
            Ok(reply) => assert!(reply.status().is_client_error(), "{at}: {reply:?}"),
            Err(error) => assert_eq!(at, 6, "{error}"),
        }
    }
    let reply = client
        .post(&address)
        .header(kind.0, kind.1)
        .body(fields)
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 200);
    assert_eq!(reply.headers()["cache-control"], "no-store");
    let answer: Value = reply.json().await.unwrap();
    assert_eq!(answer["token_type"], "Bearer");
    // Another profile's token, a key in another form, or an ID that ends the header.
    let token = answer["access_token"].as_str().unwrap();
    assert!(token.len() >= 43);
    for (id, header) in [
        ("a", format!("Basic {token}")),
        ("a", format!("bearer{token}")),
        ("a", format!("Bearer {token} ")),
        ("a%00", format!("Bearer {token}")),
        ("a%22,%20error=%22x", format!("Bearer {token}")),
        ("%0d%0aSet-Cookie:%20x=y", format!("Bearer {token}")),
        ("A", format!("Bearer {token}")),
        ("a%20", format!("Bearer {token}")),
    ] {
        let reply = client
            .post(format!("{public}/p/{id}/mcp"))
            .header("authorization", &header)
            .send()
            .await
            .unwrap();
        if header.ends_with(' ') {
            continue; // HTTP removes the space.
        }
        assert_eq!(reply.status(), 401, "{id} {header}");
        assert!(reply.headers().get("set-cookie").is_none());
        let challenge = reply.headers()["www-authenticate"].to_str().unwrap();
        assert_eq!(challenge.matches('"').count(), 2, "{challenge}");
    }
}

#[tokio::test]
async fn a_removed_app_stays_out() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let url = proxy.profile_url("a");
    let (app, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    assert_eq!(status(&url, &tokens.access).await, 200);
    let listed = me.apps("a").await;
    let id = listed[0]["id"].as_str().unwrap();
    // Nobody but me can remove it, and only its own ID does.
    let reply = proxy
        .api("DELETE", &format!("/api/apps/{id}"), &Value::Null)
        .await;
    assert_eq!(reply.status, 401);
    for other in [
        "0",
        "-1",
        "999",
        "99999999999999999999999",
        "x",
        "%2B",
        "1%20or%201=1",
        "%00",
    ] {
        let reply = me
            .api("DELETE", &format!("/api/apps/{other}"), &Value::Null)
            .await;
        assert_eq!(reply.status, 204, "{other}: {reply:?}");
    }
    assert_eq!(status(&url, &tokens.access).await, 200);

    // Removed while it makes many calls.
    let path = format!("/api/apps/{id}");
    let calls = join_all((0..30).map(|_| status(&url, &tokens.access)));
    let (calls, removed) = tokio::join!(calls, me.api("DELETE", &path, &Value::Null));
    assert_eq!(removed.status, 204);
    assert!(calls.iter().all(|it| [200, 401].contains(it)), "{calls:?}");
    assert_eq!(status(&url, &tokens.access).await, 401);
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    // Removed while its code is being swapped. Whoever came first, it has no access afterwards.
    for _ in 0..20 {
        let asking = app.ask(&url);
        let code = me.approve(&asking).await;
        let id = me.apps("a").await[0]["id"].as_str().unwrap().to_owned();
        let path = format!("/api/apps/{id}");
        let (reply, _) = tokio::join!(
            app.swap(&proxy, &code, &asking.verifier),
            me.api("DELETE", &path, &Value::Null)
        );
        if reply.status == 200 {
            assert_eq!(status(&url, &Tokens::from(&reply).access).await, 401);
        } else {
            error(&reply);
        }
        assert_eq!(me.apps("a").await, Vec::<Value>::new());
    }
}

/// OAuth 2.1, 7.5.3: "SHOULD NOT revoke any issued tokens when receiving a replayed authorization code that contains
/// invalid parameters". The code alone is in the browser's history.
#[tokio::test]
async fn a_used_code_without_its_proof_ends_nothing() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    let other = SmallApp::register(&proxy, "Other").await;
    let mut ended = Vec::new();
    for wrong in ["the proof", "the app", "the address", "the profile"] {
        let asking = app.ask(&url);
        let code = me.approve(&asking).await;
        let tokens = Tokens::from(&app.swap(&proxy, &code, &asking.verifier).await);
        let right = "v".repeat(43);
        let b = proxy.profile_url("b");
        let mut fields = vec![("grant_type", "authorization_code"), ("code", &*code)];
        fields.push((
            "client_id",
            if wrong == "the app" {
                &other.id
            } else {
                &app.id
            },
        ));
        let verifier = if wrong == "the proof" {
            &right
        } else {
            &asking.verifier
        };
        fields.push(("code_verifier", verifier));
        if wrong == "the address" {
            fields.push(("redirect_uri", "http://127.0.0.1:10/callback"));
        }
        if wrong == "the profile" {
            fields.push(("resource", &b));
        }
        assert!(refused(&proxy.token(&fields).await));
        if status(&url, &tokens.access).await != 200 {
            ended.push(wrong);
        }
    }
    assert_eq!(ended, Vec::<&str>::new(), "wrong, and it ended the access");
}

/// OAuth 2.1, 4.1.3: "verify that the code_verifier parameter is present".
#[tokio::test]
async fn a_swap_without_a_verifier_never_works() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    // An app whose verifier came out empty, or short.
    let mut worked = Vec::new();
    for verifier in [None, Some(""), Some("short")] {
        let challenge = pkce_challenge(verifier.unwrap_or_default());
        let asking = app.ask(&url);
        let old = pkce_challenge(&asking.verifier);
        let query = asking.query.replace(&old, &challenge);
        let code = me.approve(&Asking { query, ..asking }).await;
        let mut fields = vec![
            ("grant_type", "authorization_code"),
            ("client_id", &*app.id),
            ("code", &*code),
        ];
        fields.extend(verifier.map(|it| ("code_verifier", it)));
        if proxy.token(&fields).await.status == 200 {
            worked.push(verifier);
        }
        // The next one has the same challenge.
        for app in me.apps("a").await {
            let path = format!("/api/apps/{}", app["id"].as_str().unwrap());
            me.api("DELETE", &path, &Value::Null).await;
        }
    }
    assert_eq!(worked, Vec::<Option<&str>>::new());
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

/// OAuth 2.1, 5.1.1: "the string bearer is case-insensitive".
#[tokio::test]
async fn bearer_can_be_written_in_lower_case() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (_, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    for (kind, expected) in [("bearer", 200), ("Basic", 401)] {
        let header = format!("{kind} {}", tokens.access);
        let headers = [("authorization", &*header)];
        let reply = Proxy::send_to(&url, &headers, "tools/list", json!({})).await;
        assert_eq!(reply.status, expected, "{kind}");
    }
}
