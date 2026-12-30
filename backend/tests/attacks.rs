mod common;

use common::*;
use futures_util::future::join_all;
use serde_json::{Value, json};

const MINUTE: i64 = 60;
const DAY: i64 = 24 * 60 * MINUTE;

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

const FORM: &str = "application/x-www-form-urlencoded";

async fn sign_out_with_form(proxy: &Proxy, body: String) -> u16 {
    let url = proxy.profile_url("a").replace("/p/a/mcp", "/oauth/revoke");
    let request = reqwest::Client::new()
        .post(url)
        .header("content-type", FORM)
        .body(body);
    request.send().await.unwrap().status().as_u16()
}

fn with_fields(query: &str, changes: &[(&str, Option<&str>)]) -> String {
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

fn must_be_refused(reply: &Reply) -> String {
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
            assert_eq!(must_be_refused(lost), "invalid_grant");
        }
        let token = won[0].message["access_token"].as_str().unwrap();
        assert_eq!(status(&url, token).await, 401, "round {round}");
    }
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    let kept = app.sign_in(&proxy, &me, &url).await;
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let first = Tokens::from(&app.swap(&proxy, &code, &asking.verifier).await);
    assert_eq!(status(&url, &first.access).await, 200);
    proxy.wait(1800);
    assert_eq!(status(&url, &first.access).await, 200);
    let again = app.swap(&proxy, &code, &asking.verifier).await;
    assert_eq!(must_be_refused(&again), "invalid_grant");
    assert_eq!(status(&url, &first.access).await, 401);
    let another = status(&url, &kept.access).await;
    assert_eq!(another, 200, "it ended another access too");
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
        refused_everywhere(&me, &with_fields(&asking.query, &changes)).await;
    }

    let code = me.approve(&asking).await;
    let fields = [
        ("grant_type", "authorization_code"),
        ("client_id", &*app.id),
        ("redirect_uri", RETURNS_TO),
        ("code", &*code),
        ("resource", &*url),
    ];
    assert_eq!(
        must_be_refused(&proxy.token(&fields).await),
        "invalid_request"
    );
    let upper = asking.verifier.to_uppercase();
    let padded = format!("{} ", asking.verifier);
    for verifier in [&*challenge, &*upper, &*padded, &asking.verifier[..42]] {
        let reply = app.swap(&proxy, &code, verifier).await;
        assert_eq!(must_be_refused(&reply), "invalid_grant", "{verifier}");
    }
    let reply = app.swap(&proxy, &code, &asking.verifier).await;
    assert_eq!(reply.status, 200, "a wrong one used it up: {reply:?}");

    let example_of_rfc_7636 = (
        "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".to_owned(),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".to_owned(),
    );
    let every_kind_of_character = "a.b_c-d~".repeat(16);
    let its_challenge = pkce_challenge(&every_kind_of_character);
    for (verifier, challenge) in [
        example_of_rfc_7636,
        (every_kind_of_character, its_challenge),
    ] {
        let query = with_fields(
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
        must_be_refused(&proxy.token(&fields).await);
    }
    for (name, value) in right {
        for second_value in ["x", value] {
            for place in [0, right.len()] {
                let mut twice = right.to_vec();
                twice.insert(place, (name, second_value));
                let reply = proxy.token(&twice).await;
                assert_eq!(must_be_refused(&reply), "invalid_request", "{name}");
            }
        }
    }
    let reply = proxy.token(&right).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let token = reply.message["access_token"].as_str().unwrap();
    assert_eq!(status(&a, token).await, 200);
    assert_eq!(status(&b, token).await, 401);
    for no_token in [&code, &asking.verifier] {
        assert_eq!(status(&a, no_token).await, 401);
    }
}

#[tokio::test]
async fn only_this_computer_gets_a_code() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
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
        let claims_it = json!({ "client_name": "App", "redirect_uris": [address] });
        let app = SmallApp::forged(&claims_it);
        let query = with_fields(&app.ask(&url).query, &[("redirect_uri", Some(address))]);
        refused_everywhere(&me, &query).await;
    }
}

#[tokio::test]
async fn the_browser_cant_read_an_odd_address_another_way() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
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
        let query = with_fields(&asking.query, &[("redirect_uri", Some(address))]);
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
}

#[tokio::test]
async fn a_damaged_request_is_refused() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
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
        refused_everywhere(&me, &with_fields(&query, &[("client_id", Some(id))])).await;
    }
    refused_everywhere(&me, &with_fields(&query, &[("redirect_uri", None)])).await;
    for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
        for second_value in ["x", &*value] {
            let second = form(&[(&name, second_value)]);
            refused_everywhere(&me, &format!("{query}&{second}")).await;
            refused_everywhere(&me, &format!("{second}&{query}")).await;
        }
    }
    assert_eq!(me.apps("a").await, Vec::<Value>::new());
}

#[tokio::test]
async fn an_app_cant_add_anything_to_the_answer() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    let state = "x&code=theirs#a?b=\r\n%00é \"<";
    for address in [
        "http://127.0.0.1:1/callback",
        "http://127.0.0.1:65535/callback",
    ] {
        let asking = app.ask(&url);
        let changes = [("redirect_uri", Some(address)), ("state", Some(state))];
        let query = with_fields(&asking.query, &changes);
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
    let body = json!({ "query": asking.query, "approve": true, "name": "Codex" });
    let not_signed_in = proxy.api("POST", "/api/approval", &body).await;
    assert_eq!(not_signed_in.status, 401, "{not_signed_in:?}");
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
    for origin_of_another_page in [None, Some("http://evil.test"), Some("null"), Some(&*public)] {
        for kind in [
            "application/json",
            "text/plain",
            "application/x-www-form-urlencoded",
        ] {
            let mut request = reqwest::Client::new()
                .post(format!("{api}/api/approval"))
                .header("authorization", format!("Bearer {}", me.secret))
                .header("content-type", kind)
                .body(body.to_string());
            if let Some(origin) = origin_of_another_page {
                request = request.header("origin", origin);
            }
            let reply = request.send().await.unwrap();
            assert_eq!(reply.status(), 403, "{origin_of_another_page:?} {kind}");
        }
    }
    let where_apps_ask = proxy.read("/api/approval").await;
    assert_eq!(where_apps_ask.status, 404, "{where_apps_ask:?}");
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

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
    let form = || client.post(&address).header(kind.0, kind.1);
    let huge = format!("{fields}&{}", "x".repeat(3_000_000));
    let tries = [
        ("a GET", client.get(&query)),
        ("no form", client.post(&query).header(kind.0, kind.1)),
        ("no type", client.post(&address).body(fields.clone())),
        (
            "text",
            client
                .post(&address)
                .header("content-type", "text/plain")
                .body(fields.clone()),
        ),
        (
            "a web page",
            form()
                .header("origin", "http://evil.test")
                .body(fields.clone()),
        ),
        (
            "another name",
            form().header("host", "evil.test").body(fields.clone()),
        ),
        ("a huge form", form().body(huge)),
        ("no text", form().body(vec![0xff, 0xfe, b'=', 0])),
    ];
    for (what, request) in tries {
        match request.send().await {
            Ok(reply) => assert!(reply.status().is_client_error(), "{what}: {reply:?}"),
            Err(hung_up) => assert_eq!(what, "a huge form", "{hung_up}"),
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
    assert!(answer["access_token"].as_str().unwrap().len() >= 43);
}

#[tokio::test]
async fn an_id_or_a_key_in_another_form_opens_nothing_and_adds_no_header() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let public = url.replace("/p/a/mcp", "");
    let (_, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let token = tokens.access;
    assert_eq!(status(&url, &token).await, 200);
    for (id, header) in [
        ("a", format!("Basic {token}")),
        ("a", format!("bearer{token}")),
        ("a%00", format!("Bearer {token}")),
        ("a%22,%20error=%22x", format!("Bearer {token}")),
        ("%0d%0aSet-Cookie:%20x=y", format!("Bearer {token}")),
        ("A", format!("Bearer {token}")),
        ("a%20", format!("Bearer {token}")),
    ] {
        let reply = reqwest::Client::new()
            .post(format!("{public}/p/{id}/mcp"))
            .header("authorization", &header)
            .send()
            .await
            .unwrap();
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
    let (_, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    assert_eq!(status(&url, &tokens.access).await, 200);
    let listed = me.apps("a").await;
    let id = listed[0]["id"].as_str().unwrap();
    let not_signed_in = proxy
        .api("DELETE", &format!("/api/apps/{id}"), &Value::Null)
        .await;
    assert_eq!(not_signed_in.status, 401);
    for not_its_id in [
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
            .api("DELETE", &format!("/api/apps/{not_its_id}"), &Value::Null)
            .await;
        assert_eq!(reply.status, 204, "{not_its_id}: {reply:?}");
    }
    assert_eq!(status(&url, &tokens.access).await, 200);

    let path = format!("/api/apps/{id}");
    let calls = join_all((0..30).map(|_| status(&url, &tokens.access)));
    let (calls, removed) = tokio::join!(calls, me.api("DELETE", &path, &Value::Null));
    assert_eq!(removed.status, 204);
    assert!(calls.iter().all(|it| [200, 401].contains(it)), "{calls:?}");
    assert_eq!(status(&url, &tokens.access).await, 401);
    assert_eq!(me.apps("a").await, Vec::<Value>::new());
}

#[tokio::test]
async fn an_app_removed_during_its_swap_stays_out() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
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
            must_be_refused(&reply);
        }
        assert_eq!(me.apps("a").await, Vec::<Value>::new());
    }
}

async fn renew_with(proxy: &Proxy, renewal: &str, other_fields: &[(&str, &str)]) -> Reply {
    let mut fields = vec![("grant_type", "refresh_token"), ("refresh_token", renewal)];
    fields.extend(other_fields);
    proxy.token(&fields).await
}

#[tokio::test(flavor = "multi_thread")]
async fn renewals_at_the_same_moment() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, mut tokens) = SmallApp::signed_in(&proxy, &me, "Claude Code", &url).await;
    for round in 0..40 {
        let count = if round % 2 == 0 { 2 } else { 12 };
        let replies = join_all((0..count).map(|_| app.renew(&proxy, &tokens))).await;
        let all: Vec<_> = replies.iter().map(Tokens::from).collect();
        for one in &all {
            assert_eq!(
                (&one.access, &one.renewal),
                (&all[0].access, &all[0].renewal)
            );
        }
        assert_ne!(all[0].renewal, tokens.renewal);
        assert_ne!(all[0].access, tokens.access);
        assert_eq!(status(&url, &tokens.access).await, 200);
        assert_eq!(status(&url, &all[0].access).await, 200);
        tokens = all[0].clone();
    }
    assert_eq!(me.apps("a").await.len(), 1);
}

#[tokio::test]
async fn a_lost_answer_and_a_stolen_renewal() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;

    let mut last = app.sign_in(&proxy, &me, &url).await;
    for asks_again_after in [0, 28, 600, 3601, 60 * 60 * 24 * 89] {
        let lost = Tokens::from(&app.renew(&proxy, &last).await);
        proxy.wait(asks_again_after);
        let again = Tokens::from(&app.renew(&proxy, &last).await);
        assert_eq!(
            (&lost.access, &lost.renewal),
            (&again.access, &again.renewal)
        );
        proxy.wait(3599);
        let first_use = status(&url, &again.access).await;
        assert_eq!(first_use, 200, "{asks_again_after}");
        proxy.wait(59);
        let within_a_minute_of_it = app.renew(&proxy, &last).await.status;
        assert_eq!(within_a_minute_of_it, 200, "{asks_again_after}");
        last = again;
    }
    let me = proxy.sign_in(PASSWORD).await.unwrap();
    let first = last;
    let second = Tokens::from(&app.renew(&proxy, &first).await);
    let third = Tokens::from(&app.renew(&proxy, &second).await);
    let before_the_last = app.renew(&proxy, &first).await;
    assert_eq!(must_be_refused(&before_the_last), "invalid_grant");
    assert_eq!(status(&url, &third.access).await, 401);
    assert_eq!(
        must_be_refused(&app.renew(&proxy, &third).await),
        "invalid_grant"
    );

    let kept = app.sign_in(&proxy, &me, &url).await;
    let first = app.sign_in(&proxy, &me, &url).await;
    let second = Tokens::from(&app.renew(&proxy, &first).await);
    assert_eq!(status(&url, &second.access).await, 200);
    proxy.wait(61);
    let long_after_a_use = app.renew(&proxy, &first).await;
    assert_eq!(must_be_refused(&long_after_a_use), "invalid_grant");
    assert_eq!(status(&url, &second.access).await, 401);
    assert_eq!(
        must_be_refused(&app.renew(&proxy, &second).await),
        "invalid_grant"
    );
    assert_eq!(me.apps("a").await.len(), 1);
    assert_eq!(status(&url, &kept.access).await, 200);
}

#[tokio::test]
async fn a_thief_who_repeats_a_renewal_in_time_is_noticed_at_the_next_one() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    let first = app.sign_in(&proxy, &me, &url).await;
    let mine = Tokens::from(&app.renew(&proxy, &first).await);
    let theirs = Tokens::from(&app.renew(&proxy, &first).await);
    proxy.wait(3601);
    let next = Tokens::from(&app.renew(&proxy, &mine).await);
    assert_eq!(status(&url, &next.access).await, 200);
    proxy.wait(61);
    assert_eq!(
        must_be_refused(&app.renew(&proxy, &theirs).await),
        "invalid_grant"
    );
    assert_eq!(status(&url, &next.access).await, 401);
}

#[tokio::test]
async fn a_code_used_again_ends_the_access_after_a_renewal_too() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let first = Tokens::from(&app.swap(&proxy, &code, &asking.verifier).await);
    let second = Tokens::from(&app.renew(&proxy, &first).await);
    must_be_refused(&app.swap(&proxy, &code, &asking.verifier).await);
    assert_eq!(status(&url, &second.access).await, 401);
    must_be_refused(&app.renew(&proxy, &second).await);
}

#[tokio::test]
async fn a_renewal_is_only_for_its_app_and_profile() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let (a, b) = (proxy.profile_url("a"), proxy.profile_url("b"));
    let app = SmallApp::register(&proxy, "Codex").await;
    let other_app = SmallApp::register(&proxy, "Claude Code").await;
    let asking = app.ask(&a);
    let code = me.approve(&asking).await;
    let tokens = Tokens::from(&app.swap(&proxy, &code, &asking.verifier).await);
    let renewal = &*tokens.renewal;
    let id = ("client_id", &*app.id);
    for more in [
        &[("client_id", &*other_app.id)][..],
        &[],
        &[id, ("resource", &*b)],
        &[id, ("resource", "x")],
        &[id, id],
        &[id, ("refresh_token", renewal)],
        &[id, ("grant_type", "refresh_token")],
    ] {
        must_be_refused(&renew_with(&proxy, renewal, more).await);
    }
    let accent = format!("{}é{}", &renewal[..42], &renewal[44..]);
    let other = format!("{}{}", "x".repeat(43), &renewal[43..]);
    for wrong in [
        "",
        "x",
        "\0",
        &renewal[43..],
        &*accent,
        &*other,
        &*tokens.access,
        &*code,
    ] {
        must_be_refused(&renew_with(&proxy, wrong, &[id]).await);
    }
    assert_eq!(status(&a, renewal).await, 401);
    assert_eq!(status(&a, &renewal[43..]).await, 401);
    let still_works = status(&a, &tokens.access).await;
    assert_eq!(still_works, 200, "a wrong renewal ended it");
    let next = Tokens::from(&renew_with(&proxy, renewal, &[id, ("resource", &a)]).await);
    assert_eq!(status(&a, &next.access).await, 200);
    assert_eq!(status(&b, &next.access).await, 401);
}

#[tokio::test(flavor = "multi_thread")]
async fn removed_during_a_renewal() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    for _ in 0..30 {
        let tokens = app.sign_in(&proxy, &me, &url).await;
        let id = me.apps("a").await[0]["id"].as_str().unwrap().to_owned();
        let path = format!("/api/apps/{id}");
        let renewals = join_all((0..4).map(|_| app.renew(&proxy, &tokens)));
        let (replies, _) = tokio::join!(renewals, me.api("DELETE", &path, &Value::Null));
        assert_eq!(me.apps("a").await, Vec::<Value>::new());
        for reply in replies {
            if reply.status == 200 {
                let new = Tokens::from(&reply);
                assert_eq!(status(&url, &tokens.access).await, 401);
                assert_eq!(status(&url, &new.access).await, 401);
                must_be_refused(&app.renew(&proxy, &new).await);
            } else {
                must_be_refused(&reply);
            }
        }
        must_be_refused(&app.renew(&proxy, &tokens).await);
    }
}

/// OAuth 2.1, 7.5.3: "SHOULD NOT revoke" for "a replayed authorization code that contains invalid parameters".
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
    assert_eq!(
        ended,
        Vec::<&str>::new(),
        "whoever only has the code, such as from the browser's history, can end the access"
    );
}

#[tokio::test]
async fn an_app_that_lost_an_answer_can_sign_out() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, first) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    app.renew(&proxy, &first).await;
    assert_eq!(proxy.revoke(&first.renewal).await.status, 200);
    let renewed = app.renew(&proxy, &first).await.status.as_u16();
    let access = status(&url, &first.access).await;
    let left = me.apps("a").await.len();
    assert_eq!((renewed, access, left), (400, 401, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn signing_out_during_a_renewal() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    let mut left = 0;
    for _ in 0..40 {
        let tokens = app.sign_in(&proxy, &me, &url).await;
        let (_, ended) = tokio::join!(app.renew(&proxy, &tokens), proxy.revoke(&tokens.renewal));
        assert_eq!(ended.status, 200);
        left += usize::from(status(&url, &tokens.access).await == 200);
    }
    assert_eq!(left, 0, "of 40 were still signed in");
}

#[tokio::test]
async fn what_opens_a_profile_is_on_the_dashboard() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, first) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    app.renew(&proxy, &first).await;
    let shortly_before_it_ends = DAY * 90 - 10 * MINUTE;
    proxy.wait(shortly_before_it_ends);
    let again = Tokens::from(&app.renew(&proxy, &first).await);
    assert_eq!(status(&url, &again.access).await, 200);
    proxy.wait(20 * MINUTE);
    let me = proxy.sign_in(PASSWORD).await.unwrap();
    let opens = status(&url, &again.access).await == 200;
    let listed = me.apps("a").await.len();
    let renews = app.renew(&proxy, &again).await.status == 200;
    assert_eq!(
        (opens, listed, renews),
        (true, 1, true),
        "what isn't listed can't be removed"
    );
}

#[tokio::test]
async fn asking_again_doesnt_give_more_time() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let url = proxy.profile_url("a");
    let (app, first) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let other = SmallApp::register(&proxy, "Other").await;
    let second = Tokens::from(&app.renew(&proxy, &first).await);
    let on_another_profile = status(&proxy.profile_url("b"), &second.access).await;
    assert_eq!(on_another_profile, 401);
    proxy.wait(120);
    let asked_again = app.renew(&proxy, &first).await.status;
    assert_eq!(asked_again, 200, "a refused try counted as a use");
    assert_eq!(status(&url, &second.access).await, 200);
    for wait in [30, 25] {
        proxy.wait(wait);
        assert_eq!(app.renew(&proxy, &first).await.status, 200);
        assert_eq!(status(&url, &second.access).await, 200);
    }
    proxy.wait(10);
    assert!(refused(&other.renew(&proxy, &first).await));
    let b = proxy.profile_url("b");
    let fields = [
        ("grant_type", "refresh_token"),
        ("client_id", &*app.id),
        ("refresh_token", &*first.renewal),
        ("resource", &*b),
    ];
    assert!(refused(&proxy.token(&fields).await));
    let still_works = status(&url, &second.access).await;
    assert_eq!(still_works, 200, "another app or profile ended it");
    assert!(refused(&app.renew(&proxy, &first).await));
    assert_eq!(status(&url, &second.access).await, 401);
}

#[tokio::test]
async fn a_swap_without_a_verifier_never_works() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    let free_the_challenge_for_the_next_one = async || {
        for app in me.apps("a").await {
            let path = format!("/api/apps/{}", app["id"].as_str().unwrap());
            me.api("DELETE", &path, &Value::Null).await;
        }
    };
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
        free_the_challenge_for_the_next_one().await;
    }
    assert_eq!(worked, Vec::<Option<&str>>::new());
}

/// OAuth 2.1, 3.2: "Parameters sent without a value MUST be treated as if they were omitted from the request."
#[tokio::test]
async fn an_empty_field_is_like_none() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let app = SmallApp::register(&proxy, "Codex").await;
    let mut wrong = Vec::new();
    for name in ["redirect_uri", "resource", "scope", "made_up"] {
        let asking = app.ask(&proxy.profile_url("a"));
        let code = me.approve(&asking).await;
        let fields = [
            ("grant_type", "authorization_code"),
            ("client_id", &*app.id),
            ("code", &*code),
            ("code_verifier", &*asking.verifier),
        ];
        let mut more = fields.to_vec();
        more.push((name, ""));
        let mut reply = proxy.token(&more).await;
        if reply.status != 200 {
            wrong.push(format!("swap, {name}: {}", reply.text));
            reply = proxy.token(&fields).await;
        }
        let tokens = Tokens::from(&reply);
        let fields = [
            ("grant_type", "refresh_token"),
            ("client_id", &*app.id),
            ("refresh_token", &*tokens.renewal),
            (name, ""),
        ];
        let reply = proxy.token(&fields).await;
        if reply.status != 200 {
            wrong.push(format!("renewal, {name}: {}", reply.text));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

/// OAuth 2.1, 3.2.4: a missing parameter is an `invalid_request`. After `invalid_grant`, an app signs in again.
#[tokio::test]
async fn a_missing_field_is_named_as_that() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let swap = [
        ("grant_type", "authorization_code"),
        ("client_id", &*app.id),
        ("code", &*code),
        ("code_verifier", &*asking.verifier),
    ];
    let renewal = [
        ("grant_type", "refresh_token"),
        ("client_id", &*app.id),
        ("refresh_token", &*tokens.renewal),
    ];
    let mut wrong = Vec::new();
    for fields in [&swap[..], &renewal[..]] {
        for (left_out, _) in fields {
            let others = fields.iter().filter(|(name, _)| name != left_out);
            let reply = proxy.token(&others.copied().collect::<Vec<_>>()).await;
            assert_eq!(reply.status, 400);
            if reply.message["error"] != "invalid_request" {
                wrong.push(format!(
                    "{} without {left_out}: {}",
                    fields[0].1, reply.text
                ));
            }
        }
    }
    let still_works = status(&url, &tokens.access).await;
    assert_eq!(still_works, 200, "a missing field ended it");
    assert_eq!(proxy.token(&swap).await.status, 200);
    assert_eq!(proxy.token(&renewal).await.status, 200);
    assert_eq!(wrong, Vec::<String>::new());
}

#[tokio::test]
async fn long_fields_are_refused_and_end_nothing() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let long = "x".repeat(500_000);
    let profile = url.replace("/p/a/", &format!("/p/{long}/"));
    let swap = [
        ("grant_type", "authorization_code"),
        ("client_id", &*app.id),
        ("redirect_uri", RETURNS_TO),
        ("resource", &*url),
        ("code", &*code),
        ("code_verifier", &*asking.verifier),
    ];
    let renewal = [
        ("grant_type", "refresh_token"),
        ("client_id", &*app.id),
        ("resource", &*url),
        ("refresh_token", &*tokens.renewal),
    ];
    let longer = format!("{}{long}", tokens.renewal);
    for fields in [&swap[..], &renewal[..]] {
        for at in 0..fields.len() {
            for value in [&long, &profile] {
                let mut fields = fields.to_vec();
                fields[at].1 = value;
                let reply = proxy.token(&fields).await;
                assert_eq!(reply.status, 400, "{}", fields[at].0);
            }
        }
    }
    assert_eq!(status(&url, &long[..50_000]).await, 401);
    for token in [&long, &longer] {
        assert_eq!(proxy.revoke(token).await.status, 200);
    }
    let query = asking.query.replace("made-up-state", &long);
    let answer = json!({ "query": query, "approve": true });
    let approved_already = me.api("POST", "/api/approval", &answer).await;
    assert_eq!(approved_already.status, 422);
    assert_eq!(status(&url, &tokens.access).await, 200);
    assert_eq!(proxy.token(&renewal).await.status, 200);
    assert_eq!(proxy.token(&swap).await.status, 200);
}

#[tokio::test]
async fn signing_out_needs_one_token() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let renewal = ("token", &*tokens.renewal);
    for (body, expected) in [
        (String::new(), 400),
        (form(&[("token_type_hint", "refresh_token")]), 400),
        (form(&[renewal, renewal]), 400),
        (form(&[renewal, ("token", "x")]), 400),
        (form(&[("token", &format!("{}\0", tokens.renewal))]), 400),
        (form(&[("token", &tokens.renewal[..43])]), 200),
        (form(&[("token", &tokens.renewal[43..])]), 200),
        (form(&[("token", &format!("{} ", tokens.access))]), 200),
    ] {
        assert_eq!(
            sign_out_with_form(&proxy, body.clone()).await,
            expected,
            "{body}"
        );
        assert_eq!(status(&url, &tokens.access).await, 200, "{body}");
    }
    proxy.wait(61 * MINUTE);
    let over_and_with_a_wrong_hint = form(&[
        ("token", &tokens.access),
        ("token_type_hint", "refresh_token"),
    ]);
    let reply = sign_out_with_form(&proxy, over_and_with_a_wrong_hint).await;
    assert_eq!(reply, 200);
    assert!(refused(&app.renew(&proxy, &tokens).await));
}

#[tokio::test]
async fn another_app_cant_sign_it_out() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (_, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let other = SmallApp::register(&proxy, "Other").await;
    let body = form(&[("token", &tokens.renewal), ("client_id", &other.id)]);
    sign_out_with_form(&proxy, body).await;
    assert_eq!(status(&url, &tokens.access).await, 200);
}

fn delete_profile_in_the_database(proxy: &Proxy, id: &str) {
    for (table, column) in [
        ("profile_logins", "profile_id"),
        ("app_keys", "profile_id"),
        ("profiles", "id"),
    ] {
        proxy.sql(&format!("delete from {table} where {column} = '{id}'"));
    }
}

#[tokio::test]
async fn a_deleted_profile_takes_its_apps_along() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let (a, b) = (proxy.profile_url("a"), proxy.profile_url("b"));
    let app = SmallApp::register(&proxy, "Codex").await;
    let gone = app.sign_in(&proxy, &me, &a).await;
    let kept = app.sign_in(&proxy, &me, &b).await;
    let asking = app.ask(&a);
    let code = me.approve(&asking).await;
    let open = app.ask(&a);
    delete_profile_in_the_database(&proxy, "a");

    assert_eq!(status(&a, &gone.access).await, 401);
    assert!(refused(&app.renew(&proxy, &gone).await));
    assert!(refused(&app.swap(&proxy, &code, &asking.verifier).await));
    let answer = json!({ "query": open.query, "approve": true });
    let reply = me.api("POST", "/api/approval", &answer).await;
    assert_eq!(reply.status, 422, "{reply:?}");
    assert_eq!(status(&b, &kept.access).await, 200);
    assert_eq!(app.renew(&proxy, &kept).await.status, 200);
}

#[tokio::test]
async fn a_database_that_is_down_ends_nothing() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let id = me.apps("a").await[0]["id"].as_str().unwrap().to_owned();
    let path = format!("/api/apps/{id}");
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let next = app.ask(&url);
    let answer = |approve| json!({ "query": next.query, "approve": approve, "name": "Second" });
    let (yes, no) = (answer(true), answer(false));

    proxy.stop_database();
    let replies = tokio::join!(
        app.swap(&proxy, &code, &asking.verifier),
        app.renew(&proxy, &tokens),
        proxy.revoke(&tokens.renewal),
        me.api("DELETE", &path, &Value::Null),
        me.api("POST", "/api/approval", &yes),
        me.api("POST", "/api/approval", &no),
    );
    let replies = [
        replies.0, replies.1, replies.2, replies.3, replies.4, replies.5,
    ];
    for (at, reply) in replies.iter().enumerate() {
        assert_eq!(reply.status, 503, "{at}: {reply:?}");
        assert!(reply.message["go"].is_null(), "{at}: {reply:?}");
    }
    proxy.start_database().await;

    assert_eq!(status(&url, &tokens.access).await, 200);
    let swapped = app.swap(&proxy, &code, &asking.verifier).await;
    assert_eq!(swapped.status, 200, "{swapped:?}");
    assert_eq!(app.renew(&proxy, &tokens).await.status, 200);
    assert_eq!(me.apps("a").await.len(), 2);
    me.approve(&next).await;
}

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
