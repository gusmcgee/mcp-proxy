use super::{
    made_up::{Asked, *},
    *,
};
use axum::http::Method;
use backend::{
    clock,
    signin::oauth::{Account, Answer, Asked as Wanted, Once, SignIn, exchange, renew},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD as BASE64};
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use time::{Duration, OffsetDateTime};
use url::form_urlencoded;

const BACK: &str = "http://localhost:8800/signed-in";

pub fn client_at(at: &MadeUp, secret: Option<&str>) -> Client {
    Client {
        issuer: at.here.clone(),
        id: at.own("app"),
        secret: secret.map(Into::into),
        registered: false,
        secret_in: None,
    }
}

async fn once(at: &MadeUp) -> Once {
    at.says("/token", &tokens(at));
    let found = at.found().await;
    at.asked();
    Once::new(found, client_at(at, None), Wanted::default(), url(BACK)).unwrap()
}

pub fn tokens(at: &MadeUp) -> Value {
    json!({ "access_token": at.key("access"), "token_type": "Bearer" })
}

fn code(at: &MadeUp, issuer: Option<&str>) -> Answer {
    Answer {
        code: Some(at.key("code")),
        error: None,
        issuer: issuer.map(Into::into),
    }
}

fn asks(page: &Url) -> BTreeMap<String, String> {
    let all: Vec<_> = page.query_pairs().into_owned().collect();
    let asks: BTreeMap<_, _> = all.iter().cloned().collect();
    assert_eq!(asks.len(), all.len(), "nothing is there twice: {page}");
    asks
}

pub fn form(asked: &Asked) -> BTreeMap<String, String> {
    assert_eq!(asked.method, Method::POST);
    assert_eq!(
        asked.headers["content-type"],
        "application/x-www-form-urlencoded"
    );
    form_urlencoded::parse(asked.body.as_bytes())
        .into_owned()
        .collect()
}

fn pairs(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).into(), (*value).into()))
        .collect()
}

pub async fn signed_in(at: &MadeUp, once: &Once) -> Result<SignIn, Wrong> {
    exchange(&at.clients, &at.server(), once, &code(at, None)).await
}

#[tokio::test]
async fn the_page_and_the_exchange_belong_together() {
    let at = MadeUp::start().await;
    let once = once(&at).await;
    let page = once.page();
    assert!(page.as_str().starts_with(&at.url("/authorize?")));
    let mut asks = asks(&page);
    let challenge = asks.remove("code_challenge").unwrap();
    assert_eq!(asks.remove("state").unwrap(), once.state());
    let expected = pairs(&[
        ("response_type", "code"),
        ("client_id", &at.own("app")),
        ("redirect_uri", BACK),
        ("code_challenge_method", "S256"),
        ("resource", &at.url(&at.mcp)),
        ("scope", &format!("{} {}", at.own("read"), at.own("send"))),
    ]);
    assert_eq!(asks, expected);

    signed_in(&at, &once).await.unwrap();
    let asked = at.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].path, "/token");
    assert!(!asked[0].headers.contains_key("authorization"));
    let mut form = form(&asked[0]);
    let verifier = form.remove("code_verifier").unwrap();
    assert_eq!(BASE64.encode(Sha256::digest(&verifier)), challenge);
    assert!((43..=128).contains(&verifier.len()));
    let expected = pairs(&[
        ("grant_type", "authorization_code"),
        ("code", &at.key("code")),
        ("redirect_uri", BACK),
        ("client_id", &at.own("app")),
        ("resource", &at.url(&at.mcp)),
    ]);
    assert_eq!(form, expected);
}

#[tokio::test]
async fn every_sign_in_has_secrets_of_its_own() {
    let at = MadeUp::start().await;
    let mut page = at.about_sign_in();
    page["scopes_supported"] = json!(["openid"]);
    at.says(OAUTH, &page);
    let all = [once(&at).await, once(&at).await].map(|once| asks(&once.page()));
    for name in ["state", "code_challenge", "nonce"] {
        assert_ne!(all[0][name], all[1][name]);
        assert!(all[0][name].len() >= 43, "{name}");
    }
    let once = once(&at).await;
    signed_in(&at, &once).await.unwrap();
    let verifier = &form(&at.asked().pop().unwrap())["code_verifier"];
    let asks = asks(&once.page());
    assert!(!asks.values().any(|shown| shown == verifier));
    assert_ne!(asks["state"], asks["nonce"]);
}

#[tokio::test]
async fn it_asks_for_what_is_needed() {
    let at = MadeUp::start().await;
    let mut found = at.found().await;
    let own = |scope: &str| match scope {
        "openid" | "offline_access" => scope.to_owned(),
        _ => at.own(scope),
    };
    let list = |scopes: &[&str]| {
        let scopes = scopes.iter().map(|scope| own(scope));
        scopes.collect::<Vec<String>>()
    };
    for (named, also, by_hand, more, scope) in [
        (
            &["read", "send"][..],
            &[][..],
            &[][..],
            &[][..],
            Some("read send"),
        ),
        (
            &["read"],
            &["openid", "offline_access"],
            &[],
            &[],
            Some("read openid offline_access"),
        ),
        (&["read"], &["openid"], &["all"], &[], Some("all openid")),
        (
            &["read"],
            &[],
            &[],
            &["read", "delete"],
            Some("read delete"),
        ),
        (
            &["read", "openid"],
            &["openid"],
            &["all"],
            &["delete", "openid"],
            Some("all delete openid"),
        ),
        (&[], &["openid", "offline_access"], &[], &[], None),
        (&[], &["openid"], &[], &["delete"], Some("delete openid")),
        (&["openid"], &[], &[], &[], Some("openid")),
        (&["read"], &[], &["openid", "all"], &[], Some("openid all")),
    ] {
        (found.scopes, found.also) = (list(named), list(also));
        let wanted = Wanted {
            scopes: list(by_hand),
            more: list(more),
            ..Wanted::default()
        };
        let once = Once::new(found.clone(), client_at(&at, None), wanted, url(BACK)).unwrap();
        let asks = asks(&once.page());
        let expected = scope.map(|scope| scope.split(' ').map(own).collect::<Vec<_>>().join(" "));
        assert_eq!(asks.get("scope"), expected.as_ref());
        let asks_who = scope.is_some_and(|scope| scope.contains("openid"));
        assert_eq!(asks.contains_key("nonce"), asks_who, "{scope:?}");
    }
}

#[tokio::test]
async fn extras_cant_change_what_protects_the_sign_in() {
    let at = MadeUp::start().await;
    let mut found = at.found().await;
    found.prompts = vec!["select_account".into(), "consent".into()];
    let once = |extra: &[(&str, &str)], found: &AuthServer| {
        let extra = extra
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()));
        let wanted = Wanted {
            extra: extra.collect(),
            ..Wanted::default()
        };
        Once::new(found.clone(), client_at(&at, None), wanted, url(BACK))
    };
    let page = once(&[], &found).unwrap().page();
    assert_eq!(asks(&page)["prompt"], "select_account consent");
    let page = once(&[("prompt", "login"), ("access_type", "offline")], &found)
        .unwrap()
        .page();
    assert_eq!(
        (&*asks(&page)["prompt"], &*asks(&page)["access_type"]),
        ("login", "offline")
    );

    let elsewhere = AuthServer {
        authorize: url(&at.url("/authorize?team=a&prompt=none")),
        ..found.clone()
    };
    let page = once(&[("team", "b"), ("hint", "")], &elsewhere)
        .unwrap()
        .page();
    let asked = asks(&page);
    assert_eq!((&*asked["team"], &*asked["hint"]), ("b", ""));
    assert_eq!(asked["prompt"], "select_account consent");

    let usual = asks(&page);
    let more = ["nonce", "response_mode", "request", "request_uri"].map(String::from);
    for name in usual.keys().chain(&more) {
        if ["prompt", "team", "hint"].contains(&name.as_str()) {
            continue;
        }
        for name in [name.clone(), format!(" {name} ")] {
            let refused = once(&[(&name, "x")], &found);
            assert!(matches!(refused, Err(Wrong::Unusable(_))), "{name}");
        }
        found.authorize = url(&at.url(&format!("/authorize?team=a&{name}=x")));
        let asks = asks(&once(&[], &found).unwrap().page());
        assert_eq!(asks["team"], "a");
        assert_ne!(asks.get(name).map(String::as_str), Some("x"), "{name}");
    }
}

#[tokio::test]
async fn a_client_belongs_to_one_sign_in_server() {
    let at = MadeUp::start().await;
    for issuer in ["https://example.com".into(), at.url("/team"), at.url("/")] {
        let other = Client {
            issuer,
            ..client_at(&at, Some(&at.key("secret")))
        };
        let refused = Once::new(at.found().await, other, Wanted::default(), url(BACK));
        let Err(Wrong::Unusable(why)) = refused else {
            panic!("it was accepted");
        };
        assert!(why.contains("client ID"), "{why}");
    }
}

#[tokio::test]
async fn everything_that_was_agreed_is_kept() {
    let at = MadeUp::start().await;
    let mut page = tokens(&at);
    page["refresh_token"] = json!(at.key("renewal"));
    page["expires_in"] = json!(3600);
    at.says("/token", &page);
    let server = AuthServer {
        issuer: at.url("/team"),
        ..at.found().await
    };
    for registered in [false, true] {
        let client = Client {
            issuer: server.issuer.clone(),
            registered,
            ..client_at(&at, Some(&at.key("secret")))
        };
        let mut wanted = Wanted {
            scopes: vec![at.own("all")],
            more: vec![at.own("more")],
            untried: vec![at.own("new")],
            extra: vec![("team".into(), at.own("a"))],
        };
        let once = Once::new(server.clone(), client, wanted.clone(), url(BACK)).unwrap();
        let found = signed_in(&at, &once).await.unwrap();
        wanted.more.append(&mut wanted.untried);
        assert_eq!((&found.server, &found.asked), (&server, &wanted));
        assert_eq!(
            (&found.client.issuer, &found.client.id),
            (&server.issuer, &at.own("app"))
        );
        assert_eq!(found.client.registered, registered);
        at.asked();

        let renewed = renew(&at.clients, &at.server(), &found).await.unwrap();
        assert!(renewed.tokens.ends_at.unwrap() > clock::now() + Duration::minutes(59));
        let asked = at.asked().pop().unwrap();
        let both = format!("{}:{}", at.own("app"), at.key("secret"));
        let both = base64::prelude::BASE64_STANDARD.encode(both);
        assert_eq!(asked.headers["authorization"], format!("Basic {both}"));
        assert_eq!(form(&asked)["refresh_token"], at.key("renewal"));
    }
}

#[tokio::test]
async fn nothing_secret_goes_where_the_server_may_not_lead() {
    let at = MadeUp::start().await;
    let sign_in = once(&at).await;
    let elsewhere = url("https://203.0.113.1/mcp");
    let refused = exchange(&at.clients, &elsewhere, &sign_in, &code(&at, None)).await;
    assert!(matches!(refused, Err(Wrong::Unusable(_))), "{refused:?}");
    assert!(at.asked().is_empty());

    let server = AuthServer {
        userinfo: Some(url("https://169.254.169.254/who")),
        also: vec!["openid".into()],
        ..at.found().await
    };
    let once = Once::new(server, client_at(&at, None), Wanted::default(), url(BACK)).unwrap();
    let refused = signed_in(&at, &once).await;
    assert!(matches!(refused, Err(Wrong::Unusable(_))), "{refused:?}");
}

#[tokio::test]
async fn a_secret_is_sent_the_way_the_server_wants() {
    let at = MadeUp::start().await;
    at.says("/token", &tokens(&at));
    let (id, secret) = ("made:up app", "made-up-key-ü+/:%");
    for (secret_in, registered, in_header) in [
        (SecretIn::Header, false, true),
        (SecretIn::Header, true, true),
        (SecretIn::Form, false, false),
        (SecretIn::Form, true, false),
        (SecretIn::Either, false, true),
        (SecretIn::Either, true, false),
    ] {
        let found = AuthServer {
            secret_in,
            ..at.found().await
        };
        at.asked();
        let client = Client {
            id: id.into(),
            registered,
            ..client_at(&at, Some(secret))
        };
        let once = Once::new(found, client, Wanted::default(), url(BACK)).unwrap();
        signed_in(&at, &once).await.unwrap();
        let asked = at.asked().pop().unwrap();
        let header = asked
            .headers
            .get("authorization")
            .map(|header| header.to_str().unwrap());
        let form = form(&asked);
        if in_header {
            let sent = header.unwrap().strip_prefix("Basic ").unwrap();
            let sent = base64::prelude::BASE64_STANDARD.decode(sent).unwrap();
            assert_eq!(sent, b"made%3Aup+app:made-up-key-%C3%BC%2B%2F%3A%25");
            assert!(!form.contains_key("client_id") && !form.contains_key("client_secret"));
        } else {
            assert_eq!(header, None);
            assert_eq!((&*form["client_id"], &*form["client_secret"]), (id, secret));
        }
    }
}

#[tokio::test]
async fn an_answer_from_elsewhere_changes_nothing() {
    let at = MadeUp::start().await;
    let here = at.here.as_str();
    let with_slash = at.url("/");
    let on_another_host = Some("https://203.0.113.1/authorize");
    for (sends_issuer, page_elsewhere, issuer, fine) in [
        (false, None, None, true),
        (false, None, Some(here), true),
        (false, None, Some("https://evil.example"), false),
        (false, None, Some(""), false),
        (false, None, Some(with_slash.as_str()), false),
        (true, None, None, false),
        (true, None, Some(here), true),
        (false, on_another_host, None, true),
        (false, on_another_host, Some("https://203.0.113.1"), false),
        (true, on_another_host, None, false),
        (false, on_another_host, Some(here), true),
    ] {
        let mut page = at.about_sign_in();
        page["authorization_response_iss_parameter_supported"] = json!(sends_issuer);
        if let Some(elsewhere) = page_elsewhere {
            page["authorization_endpoint"] = json!(elsewhere);
        }
        at.says(OAUTH, &page);
        let once = once(&at).await;
        let server = at.server();
        let no = Answer {
            code: None,
            error: Some("access_denied".into()),
            issuer: issuer.map(Into::into),
        };
        let declined = exchange(&at.clients, &server, &once, &no)
            .await
            .unwrap_err();
        assert_eq!(declined, if fine { Wrong::Declined } else { Wrong::Forged });
        let answered = exchange(&at.clients, &server, &once, &code(&at, issuer)).await;
        if !fine {
            assert_eq!(answered.unwrap_err(), Wrong::Forged, "{issuer:?}");
            assert!(at.asked().is_empty());
            exchange(&at.clients, &server, &once, &code(&at, Some(here)))
                .await
                .unwrap();
        } else {
            answered.unwrap();
        }
    }
}

#[tokio::test]
async fn a_code_goes_only_where_its_sign_in_started() {
    let (at, other) = (MadeUp::start().await, MadeUp::start().await);
    other.says("/token", &tokens(&other));
    let once = once(&at).await;
    for page in [at.about_server(), at.about_sign_in()] {
        let moved = page.to_string().replace(&at.here, &other.here);
        at.answers(&at.about(), 200, &moved);
        at.answers(OAUTH, 200, &moved);
    }

    let from_other = code(&other, Some(&other.here));
    let refused = exchange(&at.clients, &at.server(), &once, &from_other).await;
    assert_eq!(refused.unwrap_err(), Wrong::Forged);
    assert!(at.asked().is_empty());

    signed_in(&at, &once).await.unwrap();
    assert_eq!(at.looked_at(), ["/token"]);
    assert!(other.asked().is_empty());
}

#[tokio::test]
async fn a_refusal_says_what_helps() {
    let at = MadeUp::start().await;
    let once = once(&at).await;
    for (code, error) in [
        (None, Some("server_error")),
        (None, None),
        (Some(""), None),
        (Some("x"), Some("invalid_target")),
        (Some("x"), Some("invalid_scope")),
    ] {
        let answer = Answer {
            code: code.map(Into::into),
            error: error.map(Into::into),
            issuer: None,
        };
        let wrong = exchange(&at.clients, &at.server(), &once, &answer)
            .await
            .unwrap_err();
        if error == Some("invalid_scope") {
            assert_eq!(wrong, Wrong::Permissions);
        } else {
            assert!(matches!(wrong, Wrong::Unusable(_)), "{wrong:?}");
        }
    }
    assert!(at.asked().is_empty());

    at.answers("/token", 400, "{\"error\":\"invalid_grant\"}");
    assert_eq!(signed_in(&at, &once).await.unwrap_err(), Wrong::Ended);
    at.answers("/token", 400, "{\"error\":\"invalid_scope\"}");
    assert_eq!(signed_in(&at, &once).await.unwrap_err(), Wrong::Permissions);
    at.answers("/token", 401, "{\"error\":\"invalid_client\"}");
    assert_eq!(signed_in(&at, &once).await.unwrap_err(), Wrong::ClientId);
    at.answers("/token", 502, "{\"error\":\"invalid_client\"}");
    assert_eq!(signed_in(&at, &once).await.unwrap_err(), Wrong::NoAnswer);
}

#[tokio::test]
async fn only_usable_access_is_taken() {
    let at = MadeUp::start().await;
    let once = once(&at).await;
    for (name, value) in [
        ("access_token", json!(null)),
        ("access_token", json!("")),
        ("access_token", json!("two\nlines")),
        ("access_token", json!("two words")),
        ("access_token", json!("schlüssel")),
        ("token_type", json!("DPoP")),
        ("token_type", json!(null)),
    ] {
        let mut page = tokens(&at);
        page[name] = value;
        at.says("/token", &page);
        let wrong = signed_in(&at, &once).await.unwrap_err();
        assert!(matches!(wrong, Wrong::Unusable(_)), "{page} {wrong:?}");
    }

    for (lasts, seconds) in [
        (json!(3600), Some(3600)),
        (json!("3600"), Some(3600)),
        (json!(59.5), Some(59)),
        (json!(0), Some(0)),
        (json!(null), None),
        (json!("soon"), None),
        (json!(-5), None),
        (json!(5e11), None),
        (json!(1e300), None),
    ] {
        let mut page = tokens(&at);
        page["expires_in"] = lasts;
        page["token_type"] = json!("bearer");
        at.says("/token", &page);
        let found = signed_in(&at, &once).await.unwrap();
        assert_eq!(found.tokens.access.expose_secret(), at.key("access"));
        let left = found.tokens.ends_at.map(|ends_at| ends_at - clock::now());
        let near = |left: Duration| {
            seconds.is_some_and(|all| (Duration::seconds(all) - left).abs() < Duration::seconds(5))
        };
        assert!(left.map_or(seconds.is_none(), near), "{page} {left:?}");
    }
}

struct WithAccounts {
    at: MadeUp,
    once: Once,
    nonce: String,
}

impl WithAccounts {
    async fn start() -> Self {
        let at = MadeUp::start().await;
        let mut page = at.about_sign_in();
        page["scopes_supported"] = json!(["openid", "email"]);
        page["userinfo_endpoint"] = json!(at.url("/who"));
        at.says(OAUTH, &page);
        let once = once(&at).await;
        let nonce = asks(&once.page())["nonce"].clone();
        Self { at, once, nonce }
    }

    fn claims(&self) -> Value {
        json!({
            "iss": self.at.here,
            "aud": self.at.own("app"),
            "sub": self.at.own("me"),
            "exp": OffsetDateTime::now_utc().unix_timestamp() + 3600,
            "nonce": self.nonce,
            "email": self.work(),
        })
    }

    fn work(&self) -> String {
        format!("{}@example.com", self.at.own("work"))
    }

    async fn account_from(&self, id_token: &str) -> Result<Option<Account>, Wrong> {
        let mut page = tokens(&self.at);
        page["id_token"] = json!(id_token);
        self.at.says("/token", &page);
        let found = signed_in(&self.at, &self.once).await;
        found.map(|found| found.account)
    }

    async fn account(&self, claims: &Value) -> Result<Option<Account>, Wrong> {
        self.account_from(&format!("e30.{}.c2ln", BASE64.encode(claims.to_string())))
            .await
    }

    fn known(&self, shown: &str) -> Option<Account> {
        let account = Account {
            issuer: self.at.here.clone(),
            subject: self.at.own("me"),
            shown: shown.into(),
        };
        Some(account)
    }
}

#[tokio::test]
async fn the_id_token_says_who_signed_in() {
    let who = WithAccounts::start().await;
    let usual = who.claims();
    let app = &who.at.own("app");
    assert_eq!(who.account(&usual).await.unwrap(), who.known(&who.work()));
    assert!(!who.at.looked_at().contains(&"/who".into()));
    let soon = OffsetDateTime::now_utc().unix_timestamp();
    for (changes, fine) in [
        (json!({ "aud": [app] }), true),
        (json!({ "aud": [app, "other"], "azp": app }), true),
        (json!({ "aud": [app, "other"] }), false),
        (json!({ "aud": [app, "other"], "azp": "other" }), false),
        (json!({ "azp": app }), true),
        (json!({ "azp": "other" }), false),
        (json!({ "aud": "other" }), false),
        (json!({ "aud": format!("{app}2") }), false),
        (json!({ "aud": [format!("{app}2")] }), false),
        (json!({ "aud": ["other"], "azp": app }), false),
        (json!({ "aud": null }), false),
        (json!({ "iss": "https://example.com" }), false),
        (json!({ "iss": who.at.url("/") }), false),
        (json!({ "iss": null }), false),
        (json!({ "nonce": "other" }), false),
        (json!({ "nonce": null }), false),
        (json!({ "exp": soon - 20 }), true),
        (json!({ "exp": soon - 90 }), false),
        (json!({ "exp": soon - 3600 }), false),
        (json!({ "exp": null }), false),
        (json!({ "sub": "" }), false),
        (json!({ "sub": null }), false),
    ] {
        let mut claims = usual.clone();
        for (name, value) in changes.as_object().unwrap() {
            claims[name] = value.clone();
        }
        let account = who.account(&claims).await;
        if fine {
            assert_eq!(account.unwrap(), who.known(&who.work()), "{changes}");
        } else {
            assert!(
                matches!(account, Err(Wrong::Unusable(_))),
                "{changes} {account:?}"
            );
        }
    }
    for broken in ["", "e30", "e30.%%.c2ln", "e30.e30.c2ln", "e30.bm8.c2ln"] {
        let account = who.account_from(broken).await;
        assert!(
            matches!(account, Err(Wrong::Unusable(_))),
            "{broken} {account:?}"
        );
    }
}

#[tokio::test]
async fn else_the_server_is_asked_who_signed_in() {
    let who = WithAccounts::start().await;
    let at = &who.at;
    assert_eq!(signed_in(at, &who.once).await.unwrap().account, None);
    let asked = at.asked().pop().unwrap();
    assert_eq!((asked.method, asked.path.as_str()), (Method::GET, "/who"));
    assert_eq!(
        asked.headers["authorization"],
        format!("Bearer {}", at.key("access"))
    );

    at.says(
        "/who",
        &json!({
            "iss": "https://example.com",
            "sub": at.own("me"),
            "email": "home@example.com",
        }),
    );
    let found = signed_in(at, &who.once).await.unwrap();
    assert_eq!(found.account, who.known("home@example.com"));

    let mut claims = who.claims();
    claims["email"] = Value::Null;
    assert_eq!(
        who.account(&claims).await.unwrap(),
        who.known("home@example.com")
    );
    let upper = at.own("me").to_uppercase();
    for other in ["2", &upper] {
        at.says(
            "/who",
            &json!({ "sub": other, "email": "other@example.com" }),
        );
        let account = who.account(&claims).await.unwrap();
        assert_eq!(account, who.known(&at.own("me")));
    }
    claims["name"] = json!("Work");
    at.says("/who", &json!({ "sub": at.own("me") }));
    assert_eq!(who.account(&claims).await.unwrap(), who.known("Work"));
    claims["name"] = Value::Null;
    at.answers("/who", 503, "");
    assert_eq!(
        who.account(&claims).await.unwrap(),
        who.known(&at.own("me"))
    );
    at.says("/token", &tokens(at));
    assert_eq!(signed_in(at, &who.once).await.unwrap_err(), Wrong::NoAnswer);

    for refused in [307, 401, 403] {
        at.answers("/who", refused, &json!({ "sub": at.own("me") }).to_string());
        let found = signed_in(at, &who.once).await.unwrap();
        assert_eq!(found.account, None, "{refused}");
    }
    at.says("/who", &json!({ "email": "nobody@example.com" }));
    assert_eq!(signed_in(at, &who.once).await.unwrap().account, None);

    let server = AuthServer {
        also: vec![],
        ..at.found().await
    };
    let once = Once::new(server, client_at(at, None), Wanted::default(), url(BACK)).unwrap();
    at.asked();
    assert_eq!(signed_in(at, &once).await.unwrap().account, None);
    assert_eq!(at.looked_at(), ["/token"], "it never asked to know");
    let without_asking = WithAccounts { once, ..who };
    for (nonce, fine) in [(Value::Null, true), (json!("other"), false)] {
        let mut claims = without_asking.claims();
        claims["nonce"] = nonce;
        assert_eq!(
            without_asking.account(&claims).await.is_ok(),
            fine,
            "{claims}"
        );
    }
}

#[tokio::test]
async fn an_accounts_name_is_safe_to_show() {
    let who = WithAccounts::start().await;
    for (email, username, name, shown) in [
        (
            json!("a@example.com"),
            json!("user"),
            json!("Name"),
            "a@example.com".to_owned(),
        ),
        (json!(null), json!("user"), json!("Name"), "user".into()),
        (
            json!(""),
            json!("\n"),
            json!("Na\u{7}me\r\nIgnore"),
            "NameIgnore".into(),
        ),
        (
            json!("a\u{202e}b\u{2028}\u{200b}c"),
            json!(null),
            json!(null),
            "abc".into(),
        ),
        (
            json!(
                "a\u{2066}b\u{2069}c\u{2060}d\u{feff}e\u{ad}f\u{61c}g\u{e0067}h\u{180e}i\u{fff9}j\u{200e}\u{200f}\u{115f}\u{1160}\u{ffa0}"
            ),
            json!(null),
            json!(null),
            "abcdefghij".into(),
        ),
        (
            json!("\u{3164}\u{2800} "),
            json!(" \u{200b} "),
            json!(" Na me "),
            "Na me".into(),
        ),
        (
            json!("ü".repeat(101)),
            json!(null),
            json!(null),
            "ü".repeat(100),
        ),
        (json!(7), json!(null), json!(null), who.at.own("me")),
    ] {
        let mut claims = who.claims();
        claims["email"] = email;
        claims["preferred_username"] = username;
        claims["name"] = name;
        assert_eq!(who.account(&claims).await.unwrap(), who.known(&shown));
    }
}

#[tokio::test]
async fn an_account_is_known_by_exactly_what_the_server_calls_it() {
    let who = WithAccounts::start().await;
    let server = AuthServer {
        issuer: who.at.url("/team"),
        ..who.at.found().await
    };
    let client = Client {
        issuer: server.issuer.clone(),
        ..client_at(&who.at, None)
    };
    let once = Once::new(server, client, Wanted::default(), url(BACK)).unwrap();
    let nonce = asks(&once.page())["nonce"].clone();
    let who = WithAccounts { once, nonce, ..who };
    let long = format!("Ab\u{200b} {}", who.at.own(&"x".repeat(200)));
    let mut claims = who.claims();
    (claims["iss"], claims["sub"]) = (json!(who.at.url("/team")), json!(long));
    let account = who.account(&claims).await.unwrap().unwrap();
    assert_eq!(
        (account.issuer, account.subject),
        (who.at.url("/team"), long)
    );
    (claims["email"], claims["sub"]) = (Value::Null, json!("\u{200b}"));
    who.at.is_gone("/who");
    let account = who.account(&claims).await.unwrap().unwrap();
    assert_eq!(account.shown, "an account without a name");
}
