use crate::common;

use common::*;
use futures_util::future::join_all;
use reqwest::{header::LOCATION, redirect::Policy};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use url::Url;

struct Setup {
    server: SignInServer,
    proxy: Proxy,
    me: Session,
}

const NO_BODY: Value = Value::Null;

impl Setup {
    async fn start(habits: Habits) -> Self {
        let server = SignInServer::start(habits).await;
        let profiles = json!([{ "id": PROFILE, "logins": [], "key": APP_KEY }]);
        let proxy = Proxy::start_with(&json!({ "logins": [], "profiles": profiles })).await;
        let me = proxy.signed_in().await;
        Self { server, proxy, me }
    }

    async fn start_at(&self, server: &SignInServer, name: &str, more: Value) -> Reply {
        let mut new =
            json!({ "url": server.url(), "name": name, "note": "", "profiles": [PROFILE] });
        for (field, value) in more.as_object().unwrap() {
            new[field] = value.clone();
        }
        self.me.api("POST", "/api/sign-ins", &new).await
    }

    async fn page_for(&self, name: &str) -> String {
        go(&self.start_at(&self.server, name, json!({})).await)
    }

    async fn answer_for(&self, name: &str, account: &str) -> String {
        press(&self.page_for(name).await, account).await
    }

    async fn finish(&self, answer: &str) -> Reply {
        let body = json!({ "query": answer });
        self.me.api("POST", "/api/sign-ins/finish", &body).await
    }

    async fn keep(&self, finished: &Reply) -> Reply {
        let id = finished.message["keep"].as_str().expect("nothing to keep");
        let path = format!("/api/sign-ins/{id}/keep");
        self.me.api("POST", &path, &NO_BODY).await
    }

    async fn add(&self, name: &str, account: &str) -> Value {
        let finished = self.finish(&self.answer_for(name, account).await).await;
        let kept = self.keep(&finished).await;
        assert_eq!(kept.status, 201, "{finished:?}: {kept:?}");
        kept.message
    }

    async fn logins(&self) -> BTreeMap<String, Value> {
        let logins = self.me.api("GET", "/api/logins", &NO_BODY).await.message;
        let logins = logins.as_array().unwrap().iter();
        let named = logins.map(|login| (login["name"].as_str().unwrap().into(), login.clone()));
        named.collect()
    }

    async fn names(&self) -> Vec<String> {
        self.logins().await.into_keys().collect()
    }

    async fn assert_calls_reach(&self, meant: &[(&str, &str)]) {
        let number = self.server.calls().await.len();
        let calls = |as_account: bool| -> Vec<_> {
            let calls = meant.iter().enumerate();
            let call = |(at, (login, account)): (usize, &(&str, &str))| {
                let sent_as = if as_account { account } else { login };
                Call::new(sent_as, "search", &format!("{number}-{at}"))
            };
            calls.map(call).collect()
        };
        for reply in join_all(calls(false).iter().map(|call| self.proxy.call(call))).await {
            assert!(reply.worked(), "{reply:?}");
        }
        let mut arrived = self.server.calls().await.split_off(number);
        arrived.retain(|call| call.account.is_some());
        assert_eq!(mistakes(&calls(true), &arrived), [""; 0]);
    }

    async fn codes_used(&self) -> usize {
        let visits = self.server.visits().await;
        let codes = visits
            .iter()
            .filter(|visit| visit.grant.as_deref() == Some("authorization_code"));
        codes.count()
    }
}

fn go(started: &Reply) -> String {
    assert_eq!(started.status, 200, "{started:?}");
    started.message["go"].as_str().unwrap().to_owned()
}

fn asked(page: &str, name: &str) -> Option<String> {
    let page = Url::parse(page).unwrap();
    let mut values = page.query_pairs().filter(|(one, _)| one == name);
    let value = values.next().map(|(_, value)| value.into_owned());
    assert!(values.next().is_none(), "{name} is in {page} twice");
    value
}

async fn press(page: &str, account: &str) -> String {
    let browser = reqwest::Client::builder().redirect(Policy::none());
    let pressed = format!("press={account}&password={SERVER_PASSWORD}");
    let answer = browser.build().unwrap().post(page).body(pressed).send();
    let answer = answer.await.unwrap();
    let status = answer.status();
    let Some(back) = answer.headers().get(LOCATION) else {
        panic!("{status}: {}", answer.text().await.unwrap())
    };
    let (place, query) = back.to_str().unwrap().split_once('?').unwrap();
    assert_eq!(Some(place.to_owned()), asked(page, "redirect_uri"));
    query.to_owned()
}

fn assert_refused(reply: &Reply, why: &str) {
    assert_eq!(reply.status, 422, "{why}: {reply:?}");
    let error = reply.message["error"].as_str().unwrap();
    assert!(error.contains(why), "{error:?} doesn't say {why:?}");
    assert!(error.ends_with('.'), "{error}");
    assert_eq!(secrets_in(error), [""; 0]);
}

const UNKNOWN: &str = "isn't known anymore";
const FORGED: &str = "didn't come from the server";

fn with(answer: &str, name: &str, value: Option<&str>) -> String {
    let pairs = url::form_urlencoded::parse(answer.as_bytes()).filter(|(one, _)| one != name);
    let mut changed = url::form_urlencoded::Serializer::new(String::new());
    changed.extend_pairs(pairs);
    if let Some(value) = value {
        changed.append_pair(name, value);
    }
    changed.finish()
}

#[tokio::test]
async fn a_new_login_is_saved_only_after_keep() {
    let it = Setup::start(Habits::default()).await;
    let back = format!("{}/signed-in", it.proxy.dashboard());
    let started = it
        .start_at(&it.server, "mail", json!({ "note": " For work " }))
        .await;
    let page = go(&started);
    assert!(page.starts_with(&format!("{}/authorize?", it.server.pages)));
    assert_eq!(asked(&page, "redirect_uri"), Some(back));
    let finished = it.finish(&press(&page, "work").await).await;
    assert_eq!(finished.status, 200, "{finished:?}");
    assert_eq!(finished.message["name"], "mail");
    assert_eq!(finished.message["account"], "work@example.com");
    assert_eq!(finished.message["others"], json!([]));
    let tools = finished.message["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2, "{tools:?}");
    assert_eq!(it.names().await, [""; 0]);
    assert_eq!(it.proxy.tools().await, [""; 0]);

    let kept = it.keep(&finished).await;
    assert_eq!(kept.status, 201, "{kept:?}");
    let expected = json!({
        "id": kept.message["id"],
        "name": "mail",
        "server": it.server.url().replace("/mcp", ""),
        "kind": "sign_in",
        "note": "For work",
        "problem": null,
        "tools": tools,
    });
    assert_eq!(kept.message, expected);
    assert_eq!(it.logins().await["mail"], expected);
    assert_refused(&it.keep(&finished).await, UNKNOWN);
    assert_eq!(it.proxy.tools().await, ["mail__search"]);
    it.assert_calls_reach(&[("mail", "work")]).await;

    for reply in [started, finished, kept] {
        assert_eq!(secrets_in(&reply.text), [""; 0]);
    }
    let stored = it.proxy.stored();
    assert!(stored.contains("For work") && !stored.contains("work@example.com"));
    assert_eq!(secrets_in(&stored), [""; 0]);
    assert_eq!(secrets_in(&it.proxy.logs()), [""; 0]);
}

#[tokio::test]
async fn sign_ins_side_by_side_never_mix_their_accounts() {
    let mut random = random();
    let it = Setup::start(Habits::default()).await;
    let other = SignInServer::start(Habits::default()).await;
    let servers = [&it.server, &other];
    let mut sign_ins: Vec<_> = ["work", "home"]
        .into_iter()
        .flat_map(|account| [(0, account), (1, account)])
        .enumerate()
        .map(|(number, (server, account))| (format!("login-{number}"), server, account))
        .collect();
    random.shuffle(&mut sign_ins);
    let mut answers = Vec::new();
    for (name, server, account) in &sign_ins {
        let page = go(&it.start_at(servers[*server], name, json!({})).await);
        answers.push((name, *account, press(&page, account).await));
    }
    random.shuffle(&mut answers);
    let finishing = answers.iter().map(|(name, account, answer)| {
        let it = &it;
        async move {
            let finished = it.finish(answer).await;
            assert_eq!(finished.message["name"], **name);
            assert_eq!(
                finished.message["account"],
                format!("{account}@example.com")
            );
            finished
        }
    });
    let mut finished = join_all(finishing).await;
    random.shuffle(&mut finished);
    for kept in join_all(finished.iter().map(|one| it.keep(one))).await {
        assert_eq!(kept.status, 201, "{kept:?}");
    }

    let mut calls = [Vec::new(), Vec::new()];
    for (name, server, account) in &sign_ins {
        let reply = it.proxy.call(&Call::new(name, "search", name)).await;
        assert!(reply.worked(), "{reply:?}");
        calls[*server].push(Call::new(account, "search", name));
    }
    for (server, calls) in servers.iter().zip(calls) {
        let mut arrived = server.calls().await;
        arrived.retain(|call| call.account.is_some());
        assert_eq!(mistakes(&calls, &arrived), [""; 0]);
    }
}

#[tokio::test]
async fn an_answer_works_once_in_the_session_that_started_it() {
    let it = Setup::start(Habits::default()).await;
    let other = it.proxy.sign_in(PASSWORD).await.unwrap();

    let answer = it.answer_for("mail", "work").await;
    let body = json!({ "query": answer });
    let stolen = other.api("POST", "/api/sign-ins/finish", &body).await;
    assert_refused(&stolen, UNKNOWN);
    assert_eq!(it.codes_used().await, 0);

    let both = join_all([it.finish(&answer), it.finish(&answer)]).await;
    let (worked, refused): (Vec<_>, Vec<_>) =
        both.into_iter().partition(|reply| reply.status == 200);
    assert_eq!((worked.len(), refused.len()), (1, 1));
    assert_refused(&refused[0], UNKNOWN);
    assert_eq!(it.codes_used().await, 1);

    let id = worked[0].message["keep"].as_str().unwrap();
    let path = format!("/api/sign-ins/{id}/keep");
    assert_refused(&other.api("POST", &path, &NO_BODY).await, UNKNOWN);
    assert_eq!(it.names().await, [""; 0]);
    assert_eq!(it.keep(&worked[0]).await.status, 201);
}

#[tokio::test]
async fn a_sign_in_waits_ten_minutes() {
    let it = Setup::start(Habits::default()).await;
    let [late, in_time] = [
        it.answer_for("late", "home").await,
        it.answer_for("mail", "work").await,
    ];
    it.proxy.wait(590);
    let finished = it.finish(&in_time).await;
    assert_eq!(finished.status, 200, "{finished:?}");
    it.proxy.wait(11);
    assert_refused(&it.finish(&late).await, UNKNOWN);
    assert_eq!(it.codes_used().await, 1);

    it.proxy.wait(590);
    assert_refused(&it.keep(&finished).await, UNKNOWN);
    assert_eq!(it.names().await, [""; 0]);
    it.add("mail", "work").await;
}

#[tokio::test]
async fn a_forged_answer_sends_nothing_and_uses_nothing_up() {
    let it = Setup::start(Habits::default()).await;
    let answer = it.answer_for("mail", "work").await;
    let no = |issuer: Option<&str>| {
        let no = with(&with(&answer, "code", None), "error", Some("access_denied"));
        with(&no, "iss", issuer)
    };
    for (forged, why) in [
        (with(&answer, "iss", None), FORGED),
        (with(&answer, "iss", Some("https://evil.example")), FORGED),
        (format!("{answer}&iss=https%3A%2F%2Fevil.example"), FORGED),
        (format!("{answer}&code=another"), FORGED),
        (format!("{answer}&error=access_denied&error=x"), FORGED),
        (no(None), FORGED),
        (no(Some("https://evil.example")), FORGED),
        (with(&answer, "state", Some("another")), UNKNOWN),
        (with(&answer, "state", None), UNKNOWN),
        (String::new(), UNKNOWN),
    ] {
        assert_refused(&it.finish(&forged).await, why);
        assert_eq!(it.codes_used().await, 0, "{forged}");
    }
    let finished = it.finish(&answer).await;
    assert_eq!(finished.message["account"], "work@example.com");
}

#[tokio::test]
async fn a_no_saves_nothing_and_is_told() {
    let it = Setup::start(Habits::default()).await;
    let no = it.answer_for("mail", "no").await;
    assert_refused(&it.finish(&no).await, "said no");
    assert_refused(&it.finish(&no).await, UNKNOWN);

    let answer = it.answer_for("mail", "work").await;
    let broken = with(&answer, "code", Some("made-up-key-other"));
    assert_refused(&it.finish(&broken).await, "didn't accept");
    assert_refused(&it.finish(&answer).await, UNKNOWN);
    assert_eq!(it.names().await, [""; 0]);
    it.add("mail", "work").await;
}

#[tokio::test]
async fn one_account_cant_be_two_logins_on_a_server() {
    let it = Setup::start(Habits::default()).await;
    it.add("office", "work").await;
    let answer = it.answer_for("mail", "work").await;
    assert_refused(&it.finish(&answer).await, "\"office\" already uses");

    let [first, second] = [
        it.finish(&it.answer_for("first", "home").await).await,
        it.finish(&it.answer_for("second", "home").await).await,
    ];
    let kept = join_all([it.keep(&first), it.keep(&second)]).await;
    let (worked, refused): (Vec<_>, Vec<_>) =
        kept.into_iter().partition(|reply| reply.status == 201);
    assert_eq!((worked.len(), refused.len()), (1, 1));
    let name = worked[0].message["name"].as_str().unwrap();
    assert_refused(&refused[0], &format!("{name:?} already uses"));
    let mut names = [name, "office"];
    names.sort();
    assert_eq!(it.names().await, names);
    it.assert_calls_reach(&[("office", "work"), (name, "home")])
        .await;
}

#[tokio::test]
async fn an_unknown_account_is_asked_about() {
    let who = Who::Nobody;
    let it = Setup::start(Habits {
        who,
        ..Habits::default()
    })
    .await;
    let office = it.add("office", "work").await;
    assert_eq!(office["kind"], "sign_in");
    let elsewhere = TestServer::locked().await;
    let new = json!({
        "url": elsewhere.url(), "name": "elsewhere", "note": "", "profiles": [], "key": key_of("work"),
    });
    assert_eq!(it.me.api("POST", "/api/logins", &new).await.status, 201);

    let finished = it.finish(&it.answer_for("cottage", "home").await).await;
    assert_eq!(finished.message["account"], Value::Null);
    assert_eq!(finished.message["others"], json!(["office"]));
    assert_eq!(it.names().await, ["elsewhere", "office"]);
    assert_eq!(it.keep(&finished).await.status, 201);
    it.assert_calls_reach(&[("office", "work"), ("cottage", "home")])
        .await;
}

#[tokio::test]
async fn a_login_whose_account_isnt_known_is_named() {
    let it = Setup::start(Habits::default()).await;
    it.server
        .lie(json!({ "server": { "scopes_supported": ["read"] } }))
        .await;
    it.add("office", "work").await;
    it.server.lie(json!({})).await;
    it.add("cottage", "home").await;
    let finished = it.finish(&it.answer_for("mail", "work").await).await;
    assert_eq!(finished.message["account"], "work@example.com");
    assert_eq!(finished.message["others"], json!(["office"]));
}

#[tokio::test]
async fn a_client_id_of_my_own_signs_me_in() {
    let apps_register_themselves = false;
    let it = Setup::start(Habits {
        apps_register_themselves,
        ..Habits::default()
    })
    .await;
    let without = it.start_at(&it.server, "mail", json!({})).await;
    assert_refused(&without, "client ID of your own");
    let back = format!("{}/signed-in", it.proxy.dashboard());
    let (id, secret) = it.server.enter_app_by_hand(&back).await;

    let with_client = async |own_client: Value| {
        let more = json!({ "own_client": own_client });
        it.start_at(&it.server, "mail", more).await
    };
    assert_refused(
        &with_client(json!({ "id": " " })).await,
        "Enter the client ID",
    );
    for wrong in [
        json!({ "id": id, "secret": "made-up-key-wrong" }),
        json!({ "id": id, "secret": " " }),
        json!({ "id": id }),
    ] {
        let page = go(&with_client(wrong).await);
        let refused = it.finish(&press(&page, "work").await).await;
        assert_refused(&refused, "client ID or its secret");
    }
    assert_eq!(it.names().await, [""; 0]);

    let typed = json!({ "id": format!(" {id} "), "secret": format!(" {secret}\n") });
    let started = with_client(typed).await;
    assert_eq!(asked(&go(&started), "client_id"), Some(id));
    let finished = it.finish(&press(&go(&started), "work").await).await;
    let kept = it.keep(&finished).await;
    assert_eq!(kept.status, 201, "{kept:?}");
    it.assert_calls_reach(&[("mail", "work")]).await;
    for reply in [started, finished, kept] {
        assert_eq!(secrets_in(&reply.text), [""; 0]);
    }
}

#[tokio::test]
async fn a_client_id_can_come_without_a_secret() {
    let it = Setup::start(Habits::default()).await;
    let back = format!("{}/signed-in", it.proxy.dashboard());
    let app = json!({ "id": "by-hand", "callback": back });
    it.server.mcp.set("enter-app", &app).await;
    for (name, account, own) in [
        ("mail", "work", json!({ "id": "by-hand" })),
        ("post", "home", json!({ "id": "by-hand", "secret": " " })),
    ] {
        let more = json!({ "own_client": own });
        let page = go(&it.start_at(&it.server, name, more).await);
        assert_eq!(asked(&page, "client_id"), Some("by-hand".into()));
        let finished = it.finish(&press(&page, account).await).await;
        assert_eq!(it.keep(&finished).await.status, 201, "{finished:?}");
    }
    it.assert_calls_reach(&[("mail", "work"), ("post", "home")])
        .await;
}

#[tokio::test]
async fn what_i_set_is_asked_for() {
    let scope_for_send = Some("write");
    let it = Setup::start(Habits {
        scope_for_send,
        ..Habits::default()
    })
    .await;
    let set = json!({ "scopes": " write  read\n", "extra": "access_type=offline&tenant=a%20b" });
    let page = go(&it.start_at(&it.server, "mail", set).await);
    let scope = asked(&page, "scope").unwrap();
    assert_eq!(scope, "write read openid email offline_access");
    assert_eq!(asked(&page, "access_type"), Some("offline".into()));
    assert_eq!(asked(&page, "tenant"), Some("a b".into()));

    let taken = json!({ "extra": "redirect_uri=https%3A%2F%2Fevil.example" });
    let refused = it.start_at(&it.server, "more", taken).await;
    assert_refused(&refused, "extra sign-in parameters");
}

#[tokio::test]
async fn what_cant_be_saved_is_refused_before_the_page_opens() {
    let it = Setup::start(Habits::default()).await;
    it.add("office", "work").await;
    let visits = it.server.visits().await.len();
    for (name, more, why) in [
        ("office", json!({}), "already a login with this name"),
        ("a__b", json!({}), "lowercase"),
        ("mail", json!({ "note": "a\nb" }), "200 characters"),
        ("mail", json!({ "url": "ftp://a.example" }), "web address"),
    ] {
        assert_refused(&it.start_at(&it.server, name, more).await, why);
    }
    assert_eq!(it.server.visits().await.len(), visits);
    let gone = json!({ "profiles": ["gone"] });
    let page = go(&it.start_at(&it.server, "mail", gone).await);
    let finished = it.finish(&press(&page, "home").await).await;
    assert_refused(&it.keep(&finished).await, "profile is gone");
    assert_eq!(it.names().await, ["office"]);

    let server = TestServer::locked().await;
    let body = json!({ "url": server.url() });
    let refused = it.start_at(&it.server, "mail", body).await;
    assert_refused(&refused, "has no sign-in page");
}

#[tokio::test]
async fn a_sign_in_that_cant_be_used_says_why() {
    let it = Setup::start(Habits::default()).await;
    let no_protection = json!({ "code_challenge_methods_supported": [] });
    it.server.lie(json!({ "server": no_protection })).await;
    let refused = it.start_at(&it.server, "mail", json!({})).await;
    assert_refused(&refused, "stolen code");
    it.server.lie(json!({})).await;

    let answer = it.answer_for("mail", "work").await;
    it.server.mcp.go_down();
    let refused = it.start_at(&it.server, "more", json!({})).await;
    assert_refused(&refused, "doesn't answer");
    assert_refused(&it.finish(&answer).await, "doesn't answer");
    it.server.mcp.come_back();
    assert_eq!(it.names().await, [""; 0]);
}

#[tokio::test]
async fn new_access_is_tried_before_i_am_asked() {
    let it = Setup::start(Habits::default()).await;
    for (status, why) in [
        (401, "refuses this login's access"),
        (404, "isn't an MCP server"),
    ] {
        let answer = it.answer_for("mail", "work").await;
        it.server.lie(json!({ "status": status })).await;
        assert_refused(&it.finish(&answer).await, why);
        it.server.lie(json!({})).await;
    }
    for (status, name, account) in [(403, "mail", "work"), (502, "post", "home")] {
        let answer = it.answer_for(name, account).await;
        it.server.lie(json!({ "status": status })).await;
        let finished = it.finish(&answer).await;
        assert_eq!(finished.message["tools"], Value::Null, "{finished:?}");
        let kept = it.keep(&finished).await;
        assert_eq!(kept.status, 201, "{kept:?}");
        it.server.lie(json!({})).await;
    }
    it.proxy.tools().await;
    it.assert_calls_reach(&[("mail", "work"), ("post", "home")])
        .await;
}
