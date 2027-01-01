use crate::common;

use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use common::*;
use reqwest::{RequestBuilder, Response, redirect::Policy};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use url::{Url, form_urlencoded};

const BACK: &str = "http://localhost:1234/signed-in";
const VERIFIER: &str = "a-verifier-that-is-long-enough-to-be-one-0123";

type Form = BTreeMap<&'static str, String>;

struct Hand<'a> {
    server: &'a SignInServer,
    http: reqwest::Client,
    cookie: String,
    id: String,
    secret: Option<String>,
}

impl<'a> Hand<'a> {
    fn with_app(server: &'a SignInServer, id: String, secret: Option<String>) -> Self {
        let http = reqwest::Client::builder().no_proxy();
        Self {
            server,
            http: http.redirect(Policy::none()).build().unwrap(),
            cookie: String::new(),
            id,
            secret,
        }
    }

    async fn new(server: &'a SignInServer) -> Self {
        let mut hand = Self::with_app(server, String::new(), None);
        let answer = hand.register(json!({ "redirect_uris": [BACK] })).await;
        assert_eq!(answer.status(), 201);
        let app: Value = answer.json().await.unwrap();
        hand.id = app["client_id"].as_str().unwrap().to_owned();
        hand
    }

    async fn register(&self, app: Value) -> Response {
        let url = format!("{}/register", self.server.pages);
        self.http.post(url).json(&app).send().await.unwrap()
    }

    async fn read(&self, url: &str) -> Value {
        let answer = self.http.get(url).send().await.unwrap();
        assert_eq!(answer.status(), 200, "{url}");
        answer.json().await.unwrap()
    }

    fn asks(&self) -> Form {
        Form::from([
            ("response_type", "code".into()),
            ("client_id", self.id.clone()),
            ("redirect_uri", BACK.into()),
            ("state", "a state & more".into()),
            ("scope", "openid email offline_access read".into()),
            ("nonce", "a nonce".into()),
            ("code_challenge", BASE64.encode(Sha256::digest(VERIFIER))),
            ("code_challenge_method", "S256".into()),
            ("resource", self.server.url()),
        ])
    }

    async fn send(&mut self, request: RequestBuilder) -> Response {
        let answer = request.header("cookie", &self.cookie).send().await.unwrap();
        if let Some(cookie) = answer.headers().get("set-cookie") {
            let cookie = cookie.to_str().unwrap().split(';').next().unwrap();
            self.cookie = cookie.to_owned();
        }
        answer
    }

    async fn open(&mut self, asks: &Form) -> Response {
        let url = format!("{}/authorize?{}", self.server.pages, encode(asks));
        self.send(self.http.get(url)).await
    }

    async fn press(&mut self, asks: &Form, password: &str, button: &str) -> Response {
        let url = format!("{}/authorize?{}", self.server.pages, encode(asks));
        let form = Form::from([("password", password.into()), ("press", button.into())]);
        let request = self.http.post(url).body(encode(&form));
        self.send(request.header("content-type", "application/x-www-form-urlencoded"))
            .await
    }

    async fn code(&mut self, account: &str) -> String {
        let asks = self.asks();
        let answer = self.press(&asks, SERVER_PASSWORD, account).await;
        way_back(&answer)["code"].clone()
    }

    fn swap(&self, code: &str) -> Form {
        self.with_secret(Form::from([
            ("grant_type", "authorization_code".into()),
            ("code", code.into()),
            ("client_id", self.id.clone()),
            ("redirect_uri", BACK.into()),
            ("code_verifier", VERIFIER.into()),
            ("resource", self.server.url()),
        ]))
    }

    fn renewal(&self, tokens: &Value) -> Form {
        self.with_secret(Form::from([
            ("grant_type", "refresh_token".into()),
            ("refresh_token", text(&tokens["refresh_token"])),
            ("client_id", self.id.clone()),
            ("resource", self.server.url()),
        ]))
    }

    fn with_secret(&self, mut form: Form) -> Form {
        if let Some(secret) = &self.secret {
            form.insert("client_secret", secret.clone());
        }
        form
    }

    async fn token(&self, form: &Form) -> (u16, Value) {
        let url = format!("{}/token", self.server.pages);
        let request = self.http.post(url).body(encode(form));
        let request = request.header("content-type", "application/x-www-form-urlencoded");
        let answer = request.send().await.unwrap();
        (answer.status().as_u16(), answer.json().await.unwrap())
    }

    async fn tokens(&mut self, account: &str) -> Value {
        let code = self.code(account).await;
        let (status, tokens) = self.token(&self.swap(&code)).await;
        assert_eq!(status, 200, "{tokens}");
        tokens
    }

    async fn renewed(&self, tokens: &Value) -> Value {
        let (status, tokens) = self.token(&self.renewal(tokens)).await;
        assert_eq!(status, 200, "{tokens}");
        tokens
    }

    async fn call(&self, access: &str, tool: &str) -> Reply {
        let headers = [("authorization", &*format!("Bearer {access}"))];
        let call = json!({ "name": tool, "arguments": { "text": "hello" } });
        Proxy::send_to(&self.server.url(), &headers, "tools/call", call).await
    }

    async fn works(&self, tokens: &Value) -> bool {
        let reply = self.call(&text(&tokens["access_token"]), "search").await;
        assert!(reply.worked() || reply.status == 401, "{reply:?}");
        reply.worked()
    }
}

fn encode(form: &Form) -> String {
    let mut text = form_urlencoded::Serializer::new(String::new());
    text.extend_pairs(form).finish()
}

fn text(value: &Value) -> String {
    value.as_str().expect("no text").to_owned()
}

fn way_back(answer: &Response) -> BTreeMap<String, String> {
    assert_eq!(answer.status(), 303);
    let to = Url::parse(answer.headers()["location"].to_str().unwrap()).unwrap();
    assert!(to.as_str().starts_with(BACK), "{to}");
    to.query_pairs().into_owned().collect()
}

fn but(right: &Form, name: &'static str, value: Option<&str>) -> Form {
    let mut wrong = right.clone();
    match value {
        Some(value) => wrong.insert(name, value.to_owned()),
        None => wrong.remove(name),
    };
    wrong
}

fn inside(token: &Value) -> Value {
    let token = text(token);
    let parts: Vec<_> = token.split('.').collect();
    assert_eq!(parts.len(), 3);
    serde_json::from_slice(&BASE64.decode(parts[1]).unwrap()).unwrap()
}

#[tokio::test]
async fn whoever_does_it_right_gets_in() {
    let server = SignInServer::start(Habits::default()).await;
    let mut me = Hand::new(&server).await;

    let refused = me.http.post(server.url()).body("{}").send().await.unwrap();
    assert_eq!(refused.status(), 401);
    let header = refused.headers()["www-authenticate"].to_str().unwrap();
    let (_, resource) = header.split_once("resource_metadata=\"").unwrap();
    let resource = me.read(resource.split('"').next().unwrap()).await;
    assert_eq!(resource["resource"], server.url());
    assert_eq!(resource["authorization_servers"], json!([server.pages]));
    for name in ["oauth-authorization-server", "openid-configuration"] {
        let says = me
            .read(&format!("{}/.well-known/{name}", server.pages))
            .await;
        assert_eq!(says["issuer"], server.pages);
        assert_eq!(says["token_endpoint"], format!("{}/token", server.pages));
        assert_eq!(says["code_challenge_methods_supported"], json!(["S256"]));
    }

    let asks = me.asks();
    let page = me.open(&asks).await;
    assert_eq!(page.status(), 200);
    assert!(page.text().await.unwrap().contains("Sign in as work"));
    for account in ["work", "home"] {
        let back = way_back(&me.press(&asks, SERVER_PASSWORD, account).await);
        assert_eq!(back["state"], asks["state"]);
        assert_eq!(back["iss"], server.pages);
        let (status, tokens) = me.token(&me.swap(&back["code"])).await;
        assert_eq!((status, &tokens["token_type"]), (200, &json!("Bearer")));
        assert_eq!(tokens["expires_in"], 3600);
        assert!(me.works(&tokens).await);
        assert!(me.works(&me.renewed(&tokens).await).await);
    }
    let accounts: Vec<_> = server
        .calls()
        .await
        .into_iter()
        .map(|call| call.account.unwrap())
        .collect();
    assert_eq!(accounts, ["work", "work", "home", "home"]);
    assert_eq!(server.renewals().await, 2);
}

#[tokio::test]
async fn a_wrong_way_to_the_page_is_refused() {
    let server = SignInServer::start(Habits::default()).await;
    let mut me = Hand::new(&server).await;
    let right = me.asks();
    let work = "http://localhost:1234/signed-in";

    for (name, value) in [
        ("client_id", None),
        ("client_id", Some("somebody")),
        ("redirect_uri", None),
        ("redirect_uri", Some("http://localhost:1234/signed-in/")),
        ("redirect_uri", Some("http://localhost:1235/signed-in")),
        ("redirect_uri", Some("http://127.0.0.1:1234/signed-in")),
        ("redirect_uri", Some("http://localhost:1234/signed-in?a=b")),
    ] {
        let wrong = but(&right, name, value);
        for answer in [
            me.open(&wrong).await,
            me.press(&wrong, SERVER_PASSWORD, "work").await,
        ] {
            assert_eq!(answer.status(), 400, "{name}: {value:?}");
            assert!(answer.headers().get("location").is_none());
        }
    }
    for (name, value, error) in [
        ("response_type", None, "unsupported_response_type"),
        ("response_type", Some("token"), "unsupported_response_type"),
        ("code_challenge", None, "invalid_request"),
        ("code_challenge", Some("short"), "invalid_request"),
        ("code_challenge_method", None, "invalid_request"),
        ("code_challenge_method", Some("plain"), "invalid_request"),
        ("resource", None, "invalid_target"),
        ("resource", Some(work), "invalid_target"),
        ("scope", Some("everything"), "invalid_scope"),
    ] {
        let back = way_back(&me.open(&but(&right, name, value)).await);
        assert_eq!(back["error"], error, "{name}: {value:?}");
        assert_eq!(back["state"], right["state"]);
        assert!(!back.contains_key("code"));
    }

    let wrong = me.press(&right, "made-up-key-wrong", "work").await;
    assert_eq!(wrong.status(), 403);
    let nobody = me.press(&right, SERVER_PASSWORD, "nobody").await;
    assert_eq!(nobody.status(), 403);
    let no = way_back(&me.press(&right, "", "no").await);
    assert_eq!(
        (&*no["error"], &no["state"]),
        ("access_denied", &right["state"])
    );
    assert_eq!(me.open(&right).await.status(), 200, "it let someone in");
}

#[tokio::test]
async fn a_wrong_swap_is_refused() {
    let server = SignInServer::start(Habits::default()).await;
    let mut me = Hand::new(&server).await;
    let other = Hand::new(&server).await;

    for (name, value, error) in [
        ("grant_type", None, "unsupported_grant_type"),
        ("grant_type", Some("password"), "unsupported_grant_type"),
        ("code", None, "invalid_grant"),
        ("code", Some("made-up-key-code"), "invalid_grant"),
        ("client_id", None, "invalid_client"),
        ("client_id", Some("somebody"), "invalid_client"),
        ("client_id", Some(&*other.id), "invalid_grant"),
        ("redirect_uri", None, "invalid_grant"),
        (
            "redirect_uri",
            Some("http://localhost:1235/signed-in"),
            "invalid_grant",
        ),
        ("code_verifier", None, "invalid_grant"),
        (
            "code_verifier",
            Some("another-verifier-that-is-long-enough-012345"),
            "invalid_grant",
        ),
        ("resource", None, "invalid_target"),
        ("resource", Some(&*server.pages), "invalid_target"),
    ] {
        let code = me.code("work").await;
        let (status, answer) = me.token(&but(&me.swap(&code), name, value)).await;
        let expected = if error == "invalid_client" { 401 } else { 400 };
        assert_eq!(
            (status, &answer["error"]),
            (expected, &json!(error)),
            "{name}: {value:?}"
        );
    }

    let code = me.code("work").await;
    server.wait(61).await;
    let (_, late) = me.token(&me.swap(&code)).await;
    assert_eq!(late["error"], "invalid_grant");

    let code = me.code("work").await;
    let (_, tokens) = me.token(&me.swap(&code)).await;
    assert!(me.works(&tokens).await);
    let (_, again) = me.token(&me.swap(&code)).await;
    assert_eq!(again["error"], "invalid_grant");
    assert!(!me.works(&tokens).await);
    let (_, renewal) = me.token(&me.renewal(&tokens)).await;
    assert_eq!(renewal["error"], "invalid_grant");

    assert_eq!(me.call("", "search").await.status, 401);
    assert_eq!(me.call("made-up-key-access", "search").await.status, 401);
}

#[tokio::test]
async fn access_ends_after_an_hour() {
    for renewal_works_once in [true, false] {
        let habits = Habits {
            renewal_works_once,
            ..Habits::default()
        };
        let server = SignInServer::start(habits).await;
        let mut me = Hand::new(&server).await;
        let first = me.tokens("work").await;
        let other = me.tokens("work").await;
        server.wait(3590).await;
        assert!(me.works(&first).await);
        server.wait(10).await;
        assert!(!me.works(&first).await);

        for (name, value, error) in [
            ("refresh_token", None, "invalid_grant"),
            (
                "refresh_token",
                Some("made-up-key-renewal"),
                "invalid_grant",
            ),
            ("client_id", Some("somebody"), "invalid_client"),
            ("resource", Some(&*server.pages), "invalid_target"),
        ] {
            let (_, answer) = me.token(&but(&me.renewal(&first), name, value)).await;
            assert_eq!(answer["error"], error, "{name}: {value:?}");
        }
        let second = me.renewed(&first).await;
        assert!(me.works(&second).await);
        assert_eq!(second["refresh_token"].is_string(), renewal_works_once);
        if renewal_works_once {
            let (_, stolen) = me.token(&me.renewal(&first)).await;
            assert_eq!(stolen["error"], "invalid_grant");
            assert!(!me.works(&second).await);
            let (_, ended) = me.token(&me.renewal(&second)).await;
            assert_eq!(ended["error"], "invalid_grant");
        } else {
            assert!(me.works(&me.renewed(&first).await).await);
        }
        assert!(me.works(&me.renewed(&other).await).await);
    }
}

#[tokio::test]
async fn it_remembers_who_is_signed_in() {
    let server = SignInServer::start(Habits::default()).await;
    let mut me = Hand::new(&server).await;
    let asks = me.asks();
    assert_eq!(me.open(&asks).await.status(), 200);
    me.code("home").await;

    let code = way_back(&me.open(&asks).await)["code"].clone();
    let (_, tokens) = me.token(&me.swap(&code)).await;
    assert!(me.works(&tokens).await);
    assert_eq!(server.calls().await[0].account.as_deref(), Some("home"));

    let choose = but(&asks, "prompt", Some("select_account"));
    assert_eq!(me.open(&choose).await.status(), 200);
    let sign_out = me.http.get(format!("{}/sign-out", server.pages));
    me.send(sign_out).await;
    assert_eq!(me.open(&asks).await.status(), 200);

    let habits = Habits {
        can_ask_for_the_account: false,
        ..Habits::default()
    };
    let simple = SignInServer::start(habits).await;
    let mut me = Hand::new(&simple).await;
    me.code("home").await;
    let choose = but(&me.asks(), "prompt", Some("select_account"));
    assert!(way_back(&me.open(&choose).await).contains_key("code"));
}

#[tokio::test]
async fn it_says_who_signed_in() {
    for who in [Who::IdToken, Who::Userinfo, Who::Nobody] {
        let server = SignInServer::start(Habits {
            who,
            ..Habits::default()
        })
        .await;
        let mut me = Hand::new(&server).await;
        let says = format!("{}/.well-known/oauth-authorization-server", server.pages);
        let says = me.read(&says).await;
        let mut asks = me.asks();
        if who == Who::Nobody {
            assert_eq!(way_back(&me.open(&asks).await)["error"], "invalid_scope");
            asks = but(&asks, "scope", Some("read"));
        }
        let back = way_back(&me.press(&asks, SERVER_PASSWORD, "work").await);
        let (_, tokens) = me.token(&me.swap(&back["code"])).await;
        assert_eq!(tokens["id_token"].is_string(), who == Who::IdToken);
        if who == Who::IdToken {
            let inside = inside(&tokens["id_token"]);
            assert_eq!(inside["iss"], server.pages);
            assert_eq!(inside["aud"], me.id);
            assert_eq!(inside["nonce"], "a nonce");
            assert_eq!(inside["email"], "work@example.com");
        }
        let url = says["userinfo_endpoint"].as_str();
        assert_eq!(url.is_some(), who != Who::Nobody);
        if let Some(url) = url {
            let access = text(&tokens["access_token"]);
            let answer = me.http.get(url).bearer_auth(access).send().await.unwrap();
            let account: Value = answer.json().await.unwrap();
            assert_eq!(account["email"], "work@example.com");
            let nobody = me.http.get(url).bearer_auth("x").send().await.unwrap();
            assert_eq!(nobody.status(), 401);
        }
    }

    let server = SignInServer::start(Habits::default()).await;
    let mut me = Hand::new(&server).await;
    let asks = but(&me.asks(), "scope", Some("read"));
    let back = way_back(&me.press(&asks, SERVER_PASSWORD, "work").await);
    let (_, tokens) = me.token(&me.swap(&back["code"])).await;
    assert!(me.works(&tokens).await);
    assert!(tokens["id_token"].is_null() && tokens["refresh_token"].is_null());
}

#[tokio::test]
async fn an_app_needs_an_id() {
    let server = SignInServer::start(Habits::default()).await;
    let me = Hand::new(&server).await;
    for wrong in [
        json!({}),
        json!({ "redirect_uris": [] }),
        json!({ "redirect_uris": ["http://other.example/signed-in"] }),
        json!({ "redirect_uris": ["javascript:alert(1)"] }),
    ] {
        assert_eq!(me.register(wrong.clone()).await.status(), 400, "{wrong}");
    }

    let habits = Habits {
        apps_register_themselves: false,
        ..Habits::default()
    };
    let server = SignInServer::start(habits).await;
    let nobody = Hand::with_app(&server, String::new(), None);
    let says = format!("{}/.well-known/oauth-authorization-server", server.pages);
    assert!(nobody.read(&says).await["registration_endpoint"].is_null());
    let register = nobody.register(json!({ "redirect_uris": [BACK] })).await;
    assert_eq!(register.status(), 404);

    let (id, secret) = server.enter_app_by_hand(BACK).await;
    let mut me = Hand::with_app(&server, id, Some(secret.clone()));
    let tokens = me.tokens("work").await;
    assert!(me.works(&tokens).await);
    let code = me.code("work").await;
    for right in [me.swap(&code), me.renewal(&tokens)] {
        for value in [None, Some("made-up-key-wrong")] {
            let (status, answer) = me.token(&but(&right, "client_secret", value)).await;
            assert_eq!((status, &answer["error"]), (401, &json!("invalid_client")));
        }
        let url = format!("{}/token", server.pages);
        let form = but(&but(&right, "client_secret", None), "client_id", None);
        let request = me.http.post(url).basic_auth(&me.id, Some(&secret));
        let request = request.header("content-type", "application/x-www-form-urlencoded");
        let answer = request.body(encode(&form)).send().await.unwrap();
        assert_eq!(answer.status(), 200);
    }
}

#[tokio::test]
async fn a_test_can_make_trouble() {
    let habits = Habits {
        scope_for_send: Some("write"),
        sends_issuer: false,
        ..Habits::default()
    };
    let server = SignInServer::start(habits).await;
    let mut me = Hand::new(&server).await;
    let asks = me.asks();
    let back = way_back(&me.press(&asks, SERVER_PASSWORD, "work").await);
    assert!(!back.contains_key("iss"));
    let work = me.tokens("work").await;
    let home = me.tokens("home").await;

    let refused = me.call(&text(&work["access_token"]), "send").await;
    assert_eq!(refused.status, 403);
    let more = but(&asks, "scope", Some("read write"));
    let back = way_back(&me.press(&more, SERVER_PASSWORD, "work").await);
    let (_, tokens) = me.token(&me.swap(&back["code"])).await;
    assert!(
        me.call(&text(&tokens["access_token"]), "send")
            .await
            .worked()
    );

    server.end_access("work").await;
    assert!(!me.works(&work).await && me.works(&home).await);
    let (_, ended) = me.token(&me.renewal(&work)).await;
    assert_eq!(ended["error"], "invalid_grant");

    server.hold_renewals().await;
    let renewal = me.renewal(&home);
    let before = server.renewals().await;
    let waiting = async {
        wait_for("The renewal", async || {
            (server.renewals().await > before).then_some(())
        })
        .await;
        assert!(me.works(&home).await);
        let time = std::time::Duration::from_millis(300);
        tokio::time::sleep(time).await;
        server.release_renewals().await;
        std::time::Instant::now()
    };
    let renewed = async {
        let answer = me.token(&renewal).await;
        (answer, std::time::Instant::now())
    };
    let (released, ((status, home), answered)) = tokio::join!(waiting, renewed);
    assert_eq!(status, 200);
    assert!(answered > released - std::time::Duration::from_millis(100));

    server.mcp.go_down();
    for url in [&server.url(), &server.pages] {
        let error = me.http.get(url).send().await.unwrap_err();
        assert!(error.is_connect(), "{url}: {error:?}");
    }
    server.mcp.come_back();
    assert!(me.works(&home).await);

    let says = format!("{}/.well-known/oauth-authorization-server", server.pages);
    let elsewhere = "http://localhost:1/token";
    server
        .lie(json!({ "server": { "token_endpoint": elsewhere } }))
        .await;
    assert_eq!(me.read(&says).await["token_endpoint"], elsewhere);
    server.lie(json!({ "moved": elsewhere })).await;
    let moved = me.http.get(&says).send().await.unwrap();
    assert_eq!(moved.status(), 307);
    assert_eq!(moved.headers()["location"], elsewhere);
    server.lie(json!({ "header": elsewhere })).await;
    let refused = me.http.post(server.url()).body("{}").send().await.unwrap();
    let header = refused.headers()["www-authenticate"].to_str().unwrap();
    assert!(header.contains(elsewhere), "{header}");
    server.lie(json!({})).await;
    assert_eq!(me.read(&says).await["issuer"], server.pages);
}

#[tokio::test]
async fn it_can_show_its_tools_to_anyone() {
    let habits = Habits {
        anyone_lists_tools: true,
        ..Habits::default()
    };
    let server = SignInServer::start(habits).await;
    let list = Proxy::send_to(&server.url(), &[], "tools/list", json!({})).await;
    assert!(list.message["result"]["tools"].is_array(), "{list:?}");
    let call = json!({ "name": "search", "arguments": { "text": "hello" } });
    let call = Proxy::send_to(&server.url(), &[], "tools/call", call).await;
    assert_eq!(call.status, 401);

    let closed = SignInServer::start(Habits::default()).await;
    let list = Proxy::send_to(&closed.url(), &[], "tools/list", json!({})).await;
    assert_eq!(list.status, 401);
}

#[tokio::test]
async fn one_can_be_on_the_internet() {
    let server = SignInServer::on_the_internet(Habits::default()).await;
    assert!(server.url().starts_with("http://11."), "{}", server.url());
    let mut me = Hand::new(&server).await;
    let tokens = me.tokens("work").await;
    assert!(me.works(&tokens).await);
}
