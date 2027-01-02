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

    async fn check(&self) -> Reply {
        let body = json!({ "url": self.server.url() });
        self.me.api("POST", "/api/logins/check", &body).await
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

    fn back(&self) -> String {
        format!("{}/signed-in", self.proxy.dashboard())
    }

    async fn add_with(
        &self,
        server: &SignInServer,
        name: &str,
        account: &str,
        client: &Value,
    ) -> Value {
        let page = go(&self.start_at(server, name, client.clone()).await);
        let finished = self.finish(&press(&page, account).await).await;
        let kept = self.keep(&finished).await;
        assert_eq!(kept.status, 201, "{finished:?}: {kept:?}");
        kept.message
    }

    async fn start_again(&self, login: &Value, body: Value) -> Reply {
        let path = format!("/api/logins/{}/sign-in", login["id"]);
        self.me.api("POST", &path, &body).await
    }

    async fn sign_in_again(&self, login: &Value, account: &str) -> Reply {
        let page = go(&self.start_again(login, json!({})).await);
        self.finish(&press(&page, account).await).await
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
    let checked = it.check().await;
    assert_eq!(checked.status, 200, "{checked:?}");
    assert_eq!(checked.message["needs"], "browser");
    let back = format!("{}/signed-in", it.proxy.dashboard());
    assert_eq!(checked.message["callback"], back);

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
    assert_eq!(finished.message["profiles"], json!([PROFILE]));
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
        "account": "work@example.com",
        "own_client": false,
        "permissions": ["read"],
        "note": "For work",
        "problem": null,
        "reason": null,
        "tools": tools,
        "tools_from": kept.message["tools_from"],
    });
    assert_eq!(kept.message, expected);
    assert_eq!(it.logins().await["mail"], expected);
    assert_refused(&it.keep(&finished).await, UNKNOWN);
    let named = |tool: &Value| format!("mail__{}", tool["name"].as_str().unwrap());
    let offered: Vec<_> = tools.iter().map(named).collect();
    assert_eq!(it.proxy.tools().await, offered);
    it.assert_calls_reach(&[("mail", "work")]).await;

    for reply in [checked, started, finished, kept] {
        assert_eq!(secrets_in(&reply.text), [""; 0]);
    }
    let stored = it.proxy.stored();
    assert!(stored.contains("For work") && !stored.contains("work@example.com"));
    assert_eq!(secrets_in(&stored), [""; 0]);
    assert_eq!(secrets_in(&it.proxy.logs()), [""; 0]);
}

#[tokio::test]
async fn an_app_is_approved_with_the_accounts_in_sight() {
    let it = Setup::start(Habits::default()).await;
    it.add("home", "home").await;
    it.add("office", "work").await;
    let app = SmallApp::register(&it.proxy, "Small app").await;
    let path = format!("/api/approval?{}", app.ask(&it.proxy.url()).query);
    let asked = it.me.api("GET", &path, &NO_BODY).await;
    let expected = json!([
        { "name": "home", "account": "home@example.com", "problem": null },
        { "name": "office", "account": "work@example.com", "problem": null },
    ]);
    assert_eq!(asked.message["logins"], expected, "{asked:?}");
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
    assert_eq!(office["account"], Value::Null);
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
async fn a_login_that_came_meanwhile_is_named_before_an_unknown_account_is_kept() {
    let it = Setup::start(Habits {
        who: Who::Nobody,
        ..Habits::default()
    })
    .await;
    it.add("before", "home").await;
    let mail = it.finish(&it.answer_for("mail", "work").await).await;
    assert_eq!(mail.message["others"], json!(["before"]));
    it.add("club", "work").await;
    it.add("shop", "home").await;
    assert_refused(
        &it.keep(&mail).await,
        "Meanwhile \"club\" and \"shop\" came",
    );
    assert_eq!(it.names().await, ["before", "club", "shop"]);
    assert_eq!(it.keep(&mail).await.status, 201);
    assert_eq!(it.names().await, ["before", "club", "mail", "shop"]);
}

#[tokio::test]
async fn an_unknown_account_replaces_another_only_after_keep() {
    let who = Who::Nobody;
    let it = Setup::start(Habits {
        who,
        ..Habits::default()
    })
    .await;
    let office = it.add("office", "work").await;
    let again = it.sign_in_again(&office, "home").await;
    assert_eq!(again.message["account"], Value::Null, "{again:?}");
    assert_eq!(again.message["others"], json!([]));
    assert_eq!(again.message["is_new"], false);
    it.assert_calls_reach(&[("office", "work")]).await;
    let kept = it.keep(&again).await;
    assert_eq!(kept.status, 201, "{kept:?}");
    assert_eq!(kept.message["id"], office["id"]);
    assert_eq!(it.names().await, ["office"]);
    it.assert_calls_reach(&[("office", "home")]).await;
}

#[tokio::test]
async fn signing_in_again_replaces_only_the_same_account() {
    let it = Setup::start(Habits::default()).await;
    let work = it.add("office", "work").await;
    it.add("home", "home").await;
    it.proxy
        .sql("update logins set problem = 'sign_in' where label = 'office'");

    let wrong = it.sign_in_again(&work, "home").await;
    assert_refused(&wrong, "home@example.com");
    assert_refused(&wrong, "work@example.com");
    assert_eq!(it.logins().await["office"]["problem"], "sign_in");
    it.assert_calls_reach(&[("office", "work")]).await;

    it.server.end_access("work").await;
    let ended = it.proxy.call(&Call::new("office", "search", "ended")).await;
    assert!(ended.text.contains("Sign in again"), "{ended:?}");
    assert_eq!(it.logins().await["office"]["problem"], "sign_in");
    let again = it.sign_in_again(&work, "work").await;
    assert_eq!(again.status, 200, "{again:?}");
    assert_eq!(again.message["keep"], Value::Null);
    assert_eq!(again.message["profiles"], json!([]));
    assert_eq!(again.message["account"], "work@example.com");
    let signed_in = &it.logins().await["office"];
    assert_eq!(*signed_in, with_newer_tools(&work, signed_in));
    it.assert_calls_reach(&[("office", "work"), ("home", "home")])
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
async fn an_account_that_gets_known_later_is_compared_then() {
    let it = Setup::start(Habits::default()).await;
    it.server
        .lie(json!({ "server": { "scopes_supported": ["read"] } }))
        .await;
    let office = it.add("office", "work").await;
    assert_eq!(office["account"], Value::Null);
    it.server.lie(json!({})).await;

    let finished = it.finish(&it.answer_for("mail", "work").await).await;
    assert_eq!(finished.message["others"], json!(["office"]));
    let mail = it.keep(&finished).await.message;
    let refused = it.sign_in_again(&office, "work").await;
    assert_refused(&refused, "\"mail\" already uses");

    let asks = it.sign_in_again(&office, "home").await;
    assert_eq!(asks.message["account"], "home@example.com", "{asks:?}");
    assert_eq!(it.logins().await["office"], office);
    assert_eq!(it.keep(&asks).await.status, 201);
    let logins = it.logins().await;
    assert_eq!(logins["office"]["account"], "home@example.com");
    assert_eq!(logins["mail"], mail);
}

#[tokio::test]
async fn an_account_that_cant_be_told_anymore_is_asked_about() {
    let it = Setup::start(Habits::default()).await;
    let office = it.add("office", "work").await;
    it.server
        .lie(json!({ "server": { "scopes_supported": ["read"] } }))
        .await;
    let asks = it.sign_in_again(&office, "work").await;
    assert_eq!(asks.message["account"], Value::Null, "{asks:?}");
    assert_eq!(asks.message["before"], Value::Null);
    assert_eq!(it.logins().await["office"], office);
    assert_eq!(it.keep(&asks).await.status, 201);
    assert_eq!(it.logins().await["office"]["account"], Value::Null);
}

#[tokio::test]
async fn accounts_numbered_anew_are_named_until_one_is_the_same_again() {
    let it = Setup::start(Habits::default()).await;
    let office = it.add("office", "work").await;
    let cottage = it.add("cottage", "home").await;
    it.server.name_accounts_anew().await;

    let new = it.finish(&it.answer_for("mail", "work").await).await;
    assert_eq!(new.message["before"], Value::Null, "{new:?}");
    assert_eq!(new.message["others"], json!(["cottage", "office"]));
    let wrong = it.sign_in_again(&office, "home").await;
    assert_eq!(wrong.message["before"], "work@example.com", "{wrong:?}");
    assert_eq!(wrong.message["account"], "home@example.com");
    assert_eq!(wrong.message["others"], json!(["cottage"]));
    assert_eq!(it.logins().await["office"], office);
    it.assert_calls_reach(&[("office", "work"), ("cottage", "home")])
        .await;

    let right = it.sign_in_again(&office, "work").await;
    assert_eq!(it.keep(&right).await.status, 201, "{right:?}");
    let taken = it.sign_in_again(&cottage, "work").await;
    assert_refused(&taken, "\"office\" already uses");
    let again = it.sign_in_again(&office, "work").await;
    assert_eq!(again.status, 200, "{again:?}");
    assert_eq!(again.message["keep"], Value::Null);
    it.assert_calls_reach(&[("office", "work"), ("cottage", "home")])
        .await;
}

#[tokio::test]
async fn numbers_for_each_client_id_are_compared_only_within_one() {
    let it = Setup::start(Habits::default()).await;
    it.server.lie(json!({ "numbersPerApp": true })).await;
    let office = it.add("office", "work").await;
    let asks = it.sign_in_again(&office, "work").await;
    assert_eq!(asks.message["before"], "work@example.com", "{asks:?}");
    assert_eq!(it.logins().await["office"], office);

    let back = format!("{}/signed-in", it.proxy.dashboard());
    let app = json!({ "id": "by-hand", "callback": back });
    it.server.mcp.set("enter-app", &app).await;
    let own = json!({ "own_client": { "id": "by-hand" } });
    let page = go(&it.start_again(&office, own).await);
    let asks = it.finish(&press(&page, "work").await).await;
    assert_eq!(it.keep(&asks).await.status, 201, "{asks:?}");
    assert_refused(&it.sign_in_again(&office, "home").await, "home@example.com");
    let again = it.sign_in_again(&office, "work").await;
    assert_eq!(again.status, 200, "{again:?}");
    assert_eq!(again.message["keep"], Value::Null);
}

#[tokio::test]
async fn an_account_that_a_login_got_meanwhile_is_named_before_another_is_kept() {
    let it = Setup::start(Habits::default()).await;
    it.server
        .lie(json!({ "server": { "scopes_supported": ["read"] } }))
        .await;
    let office = it.add("office", "work").await;
    it.server.lie(json!({})).await;
    let late = it.sign_in_again(&office, "home").await;
    assert_eq!(late.message["before"], Value::Null, "{late:?}");
    it.server.name_accounts_anew().await;
    let first = it.sign_in_again(&office, "work").await;
    assert_eq!(it.keep(&first).await.status, 201, "{first:?}");

    it.add("cottage", "home").await;

    let refused = it.keep(&late).await;
    for why in [
        "Meanwhile \"office\" got the account work@example.com",
        "Meanwhile \"cottage\" came to this server",
    ] {
        assert_refused(&refused, why);
    }
    it.assert_calls_reach(&[("office", "work"), ("cottage", "home")])
        .await;
    assert_eq!(it.keep(&late).await.status, 201);
    it.assert_calls_reach(&[("office", "home")]).await;
}

#[tokio::test]
async fn nothing_that_still_uses_the_old_access_can_touch_the_new_one() {
    let it = Setup::start(Habits::default()).await;
    let work = it.add("office", "work").await;
    it.proxy
        .sql("create table before as select access_version, sign_in_version from logins");
    assert_eq!(it.sign_in_again(&work, "work").await.status, 200);
    for version in ["access_version", "sign_in_version"] {
        let newer = format!("(select {version} from logins) > (select {version} from before)");
        assert!(it.proxy.holds(&newer), "{version}");
    }
}

#[tokio::test]
async fn a_login_deleted_meanwhile_doesnt_come_back() {
    let it = Setup::start(Habits::default()).await;
    let work = it.add("office", "work").await;
    let page = go(&it.start_again(&work, json!({})).await);
    let answer = press(&page, "work").await;
    let path = format!("/api/logins/{}", work["id"]);
    assert_eq!(it.me.api("DELETE", &path, &NO_BODY).await.status, 204);
    assert_refused(&it.finish(&answer).await, "gone");
    assert_eq!(it.names().await, [""; 0]);
    assert_refused(&it.start_again(&work, json!({})).await, "gone");
}

async fn open_login(it: &Setup, name: &str, address: &str) -> Value {
    let new = json!({ "url": address, "name": name, "note": "", "profiles": [PROFILE] });
    let added = it.me.api("POST", "/api/logins", &new).await;
    assert_eq!(added.status, 201, "{added:?}");
    added.message
}

async fn open_to_lists() -> Setup {
    let anyone_lists_tools = true;
    let habits = Habits {
        anyone_lists_tools,
        ..Habits::default()
    };
    Setup::start(habits).await
}

#[tokio::test]
async fn a_login_without_a_key_signs_in_and_keeps_its_switches() {
    let it = open_to_lists().await;
    let app = json!({ "id": "by-hand", "callback": it.back() });
    it.server.mcp.set("enter-app", &app).await;
    let with_query = format!("{}?read_only=true", it.server.url());
    for (name, address, account, own) in [
        ("notes", it.server.url(), "work", json!({})),
        (
            "tasks",
            with_query,
            "home",
            json!({ "own_client": { "id": "by-hand" } }),
        ),
    ] {
        let login = open_login(&it, name, &address).await;
        let id = &login["id"];
        let switches = json!({ "on": [], "off": ["send"] });
        let path = format!("/api/profiles/{PROFILE}/logins/{id}/tools");
        assert_eq!(it.me.api("PUT", &path, &switches).await.status, 204);
        let told = it.proxy.call(&Call::new(name, "search", "before")).await;
        assert!(told.text.contains("Sign in"), "{told:?}");
        let before = it.logins().await[name].clone();
        assert_eq!(before["problem"], "sign_in");
        let profiles = it.me.api("GET", "/api/profiles", &NO_BODY).await.message;

        let page = go(&it.start_again(&login, own).await);
        let signed_in = it.finish(&press(&page, account).await).await;
        assert_eq!(
            signed_in.message["account"],
            format!("{account}@example.com")
        );
        assert_eq!(signed_in.message["before"], Value::Null);
        assert_eq!(it.logins().await[name], before);

        let kept = it.keep(&signed_in).await;
        assert_eq!(kept.status, 201, "{kept:?}");
        assert_eq!(kept.message["id"], *id);
        assert_eq!(kept.message["kind"], "sign_in");
        assert_eq!(kept.message["problem"], Value::Null);
        let same = it.me.api("GET", "/api/profiles", &NO_BODY).await.message;
        assert_eq!(same, profiles);
    }
    it.assert_calls_reach(&[("notes", "work"), ("tasks", "home")])
        .await;
}

#[tokio::test]
async fn a_key_that_a_login_got_meanwhile_stays() {
    let it = open_to_lists().await;
    let notes = open_login(&it, "notes", &it.server.url()).await;
    let signed_in = it.sign_in_again(&notes, "work").await;
    let path = format!("/api/logins/{}", notes["id"]);
    let key = json!({ "key": "made-up-key" });
    assert_eq!(it.me.api("PATCH", &path, &key).await.status, 200);
    assert_refused(&it.keep(&signed_in).await, "got a key meanwhile");
    assert_eq!(it.logins().await["notes"]["kind"], "key");
}

#[tokio::test]
async fn a_first_sign_in_that_cant_work_says_what_to_do() {
    let it = open_to_lists().await;
    let notes = open_login(&it, "notes", &it.server.url()).await;
    it.server
        .lie(json!({ "resource": { "scopes_supported": ["admin"] } }))
        .await;
    let refused = it.sign_in_again(&notes, "work").await;
    assert_refused(
        &refused,
        "use \"Sign in with settings\" in the login's menu",
    );
    let settings = json!({ "scopes": "read", "extra": "tenant=a" });
    let page = go(&it.start_again(&notes, settings).await);
    assert_eq!(asked(&page, "tenant"), Some("a".into()));
    let signed_in = it.finish(&press(&page, "work").await).await;
    let kept = it.keep(&signed_in).await;
    assert_eq!(kept.message["id"], notes["id"], "{kept:?}");
    assert_eq!(kept.message["permissions"], json!(["read"]));

    let without_page = TestServer::open().await;
    let plain = open_login(&it, "plain", &without_page.url()).await;
    let refused = it.start_again(&plain, json!({})).await;
    assert_refused(&refused, "has no sign-in page. It may want a key instead.");
}

#[tokio::test]
async fn a_login_with_a_key_cant_sign_in_on_a_page() {
    let it = Setup::start(Habits::default()).await;
    let server = TestServer::locked().await;
    let new = json!({
        "url": server.url(), "name": "keys", "note": "", "profiles": [], "key": key_of("work"),
    });
    let login = it.me.api("POST", "/api/logins", &new).await.message;
    let refused = it.start_again(&login, json!({})).await;
    assert_refused(&refused, "has a key, so change that instead");
}

#[tokio::test]
async fn a_client_id_of_my_own_works_and_can_be_used_again() {
    let apps_register_themselves = false;
    let it = Setup::start(Habits {
        apps_register_themselves,
        ..Habits::default()
    })
    .await;
    let checked = it.check().await.message;
    assert_eq!(checked["needs"], "own_client");
    assert_eq!(checked["reusable"], json!([]));
    let without = it.start_at(&it.server, "mail", json!({})).await;
    assert_refused(&without, "client ID of your own");
    let back = checked["callback"].as_str().unwrap();
    let (id, secret) = it.server.enter_app_by_hand(back).await;

    let with_client = async |name: &str, own_client: Value| {
        let more = json!({ "own_client": own_client });
        it.start_at(&it.server, name, more).await
    };
    let empty = with_client("mail", json!({ "id": " " })).await;
    assert_refused(&empty, "Enter the client ID");
    for wrong in [
        json!({ "id": id, "secret": "made-up-key-wrong" }),
        json!({ "id": id, "secret": " " }),
        json!({ "id": id }),
    ] {
        let page = go(&with_client("mail", wrong).await);
        let refused = it.finish(&press(&page, "work").await).await;
        assert_refused(&refused, "client ID or its secret");
    }
    assert_eq!(it.names().await, [""; 0]);

    let typed = json!({ "id": format!(" {id} "), "secret": format!(" {secret}\n") });
    let started = with_client("office", typed).await;
    let finished = it.finish(&press(&go(&started), "work").await).await;
    let office = it.keep(&finished).await;
    assert_eq!(office.message["own_client"], true, "{office:?}");
    let login = office.message["id"].clone();
    let checked = it.check().await;
    let reusable = json!([{ "login": login, "name": "office" }]);
    assert_eq!(checked.message["reusable"], reusable);

    let started = with_client("cottage", json!({ "from_login": login })).await;
    assert_eq!(asked(&go(&started), "client_id"), Some(id.clone()));
    let finished = it.finish(&press(&go(&started), "home").await).await;
    assert_eq!(it.keep(&finished).await.status, 201);
    it.assert_calls_reach(&[("office", "work"), ("cottage", "home")])
        .await;

    let again = it.start_again(&office.message, json!({})).await;
    assert_eq!(asked(&go(&again), "client_id"), Some(id.clone()));
    let corrected = json!({ "own_client": { "id": "corrected" } });
    let again = it.start_again(&office.message, corrected).await;
    assert_eq!(asked(&go(&again), "client_id"), Some("corrected".into()));
    for reply in [started, finished, office, checked, again] {
        assert_eq!(secrets_in(&reply.text), [""; 0]);
    }
}

struct Shared {
    it: Setup,
    id: String,
    old: String,
    office: Value,
    cottage: Value,
}

impl Shared {
    async fn start() -> Self {
        let it = Setup::start(Habits {
            who: Who::Nobody,
            ..Habits::default()
        })
        .await;
        let (id, old) = it.server.enter_app_by_hand(&it.back()).await;
        let typed = own(&id, &old);
        let office = it.add_with(&it.server, "office", "work", &typed).await;
        let cottage = it.add_with(&it.server, "cottage", "home", &typed).await;
        Self {
            it,
            id,
            old,
            office,
            cottage,
        }
    }

    async fn an_hour_later(&self) {
        self.it.server.wait(3601).await;
        self.it.proxy.wait(3601);
    }
}

fn own(id: &str, secret: &str) -> Value {
    json!({ "own_client": { "id": id, "secret": secret } })
}

#[tokio::test]
async fn a_corrected_secret_goes_to_every_login_with_that_client_id() {
    let shared = Shared::start().await;
    let Shared {
        it,
        id,
        old,
        office,
        ..
    } = &shared;
    it.add("registered", "home").await;
    let (other, its_own) = it.server.enter_app("another-id", &it.back()).await;
    it.add_with(&it.server, "other", "work", &own(&other, &its_own))
        .await;
    let elsewhere = SignInServer::start(Habits::default()).await;
    elsewhere.enter_app(id, &it.back()).await;
    it.add_with(&elsewhere, "elsewhere", "work", &own(id, old))
        .await;
    let all = [
        ("office", "work"),
        ("cottage", "home"),
        ("registered", "home"),
        ("other", "work"),
    ];
    let wrong = it.start_again(office, own(id, "made-up-key-wrong")).await;
    let refused = it.finish(&press(&go(&wrong), "work").await).await;
    assert_refused(&refused, "client ID or its secret");
    shared.an_hour_later().await;
    it.assert_calls_reach(&all).await;

    let new = it.server.change_client_secret(id).await;
    shared.an_hour_later().await;
    for login in ["office", "cottage"] {
        let refused = it.proxy.call(&Call::new(login, "search", "old")).await;
        assert!(refused.text.contains("client ID"), "{refused:?}");
        assert_eq!(it.logins().await[login]["problem"], "client_id");
    }
    let corrected = it.start_again(office, own(id, &new)).await;
    let finished = it.finish(&press(&go(&corrected), "work").await).await;
    assert_eq!(it.logins().await["cottage"]["problem"], "client_id");
    assert_eq!(it.keep(&finished).await.status, 201, "{finished:?}");
    for (name, login) in it.logins().await {
        assert_eq!(login["problem"], Value::Null, "{name}");
    }
    it.assert_calls_reach(&all).await;
    elsewhere.wait(3601).await;
    let call = Call::new("elsewhere", "search", "its own secret");
    let reply = it.proxy.call(&call).await;
    assert!(reply.worked(), "{reply:?}");
}

#[tokio::test]
async fn the_same_secret_entered_again_helps_every_login_that_was_refused() {
    let shared = Shared::start().await;
    let it = &shared.it;
    it.proxy.sql("update logins set problem = 'client_id'");
    let again = own(&shared.id, &shared.old);
    let again = it.start_again(&shared.office, again).await;
    let finished = it.finish(&press(&go(&again), "work").await).await;
    assert_eq!(it.keep(&finished).await.status, 201, "{finished:?}");
    assert_eq!(it.logins().await["cottage"]["problem"], Value::Null);
}

#[tokio::test]
async fn an_old_secret_that_is_saved_late_replaces_no_corrected_one() {
    let shared = Shared::start().await;
    let Shared {
        it,
        id,
        office,
        cottage,
        ..
    } = &shared;
    let late = it.sign_in_again(cottage, "home").await;
    let new = it.server.change_client_secret(id).await;
    let corrected = it.start_again(office, own(id, &new)).await;
    let finished = it.finish(&press(&go(&corrected), "work").await).await;
    assert_eq!(it.keep(&finished).await.status, 201, "{finished:?}");
    assert_eq!(it.keep(&late).await.status, 201, "{late:?}");
    shared.an_hour_later().await;
    it.assert_calls_reach(&[("office", "work"), ("cottage", "home")])
        .await;
}

#[tokio::test]
async fn a_late_refusal_of_the_old_secret_changes_nothing() {
    let shared = Shared::start().await;
    let Shared { it, id, office, .. } = &shared;
    let new = it.server.change_client_secret(id).await;
    shared.an_hour_later().await;
    it.server.hold_renewals().await;
    let call = Call::new("cottage", "search", "late");
    let correct = async {
        wait_for("The renewal", async || {
            (it.server.renewals().await == 1).then_some(())
        })
        .await;
        let corrected = it.start_again(office, own(id, &new)).await;
        let finished = it.finish(&press(&go(&corrected), "work").await).await;
        assert_eq!(it.keep(&finished).await.status, 201, "{finished:?}");
        it.server.release_renewals().await;
    };
    let (refused, ()) = tokio::join!(it.proxy.call(&call), correct);
    assert!(refused.text.contains("client ID"), "{refused:?}");
    assert_eq!(it.logins().await["cottage"]["problem"], Value::Null);
    it.assert_calls_reach(&[("office", "work"), ("cottage", "home")])
        .await;
}

#[tokio::test]
async fn a_client_id_that_works_is_offered_first() {
    let shared = Shared::start().await;
    let it = &shared.it;
    let offered = async || {
        let checked = it.check().await.message;
        let reusable = checked["reusable"].as_array().unwrap().iter();
        let names = reusable.map(|login| login["name"].as_str().unwrap().to_owned());
        names.collect::<Vec<_>>()
    };
    assert_eq!(offered().await, ["cottage", "office"]);
    it.proxy
        .sql("update logins set problem = 'client_id' where label = 'cottage'");
    assert_eq!(offered().await, ["office", "cottage"]);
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
async fn a_client_id_never_goes_to_another_sign_in_server() {
    let apps_register_themselves = false;
    let habits = Habits {
        apps_register_themselves,
        ..Habits::default()
    };
    let it = Setup::start(habits).await;
    let other = SignInServer::start(habits).await;
    let registering = SignInServer::start(Habits::default()).await;
    let back = format!("{}/signed-in", it.proxy.dashboard());
    let (id, secret) = it.server.enter_app_by_hand(&back).await;
    let own = json!({ "own_client": { "id": id, "secret": secret } });
    let page = go(&it.start_at(&it.server, "office", own).await);
    let office = it
        .keep(&it.finish(&press(&page, "work").await).await)
        .await
        .message;

    let from = |login: &Value| json!({ "own_client": { "from_login": login["id"] } });
    let refused = it.start_at(&other, "cottage", from(&office)).await;
    assert_refused(&refused, "belongs to another sign-in server");
    let body = json!({ "url": other.url() });
    let checked = it.me.api("POST", "/api/logins/check", &body).await;
    assert_eq!(checked.message["reusable"], json!([]));

    let page = go(&it.start_at(&registering, "notes", json!({})).await);
    let notes = it
        .keep(&it.finish(&press(&page, "work").await).await)
        .await
        .message;
    let refused = it.start_at(&registering, "more", from(&notes)).await;
    assert_refused(&refused, "has no client ID of its own");
    let refused = it
        .start_at(&registering, "more", from(&json!({ "id": 999 })))
        .await;
    assert_refused(&refused, "has no client ID of its own");
}

#[tokio::test]
async fn what_i_set_and_what_a_tool_needed_is_asked_for() {
    let scope_for_send = Some("write");
    let it = Setup::start(Habits {
        scope_for_send,
        ..Habits::default()
    })
    .await;
    let set = json!({ "scopes": " read  openid\n", "extra": "access_type=offline&tenant=a%20b" });
    let page = go(&it.start_at(&it.server, "mail", set).await);
    let scope = asked(&page, "scope").unwrap();
    assert_eq!(scope, "read openid email offline_access");
    assert_eq!(asked(&page, "access_type"), Some("offline".into()));
    assert_eq!(asked(&page, "tenant"), Some("a b".into()));
    let finished = it.finish(&press(&page, "work").await).await;
    let mail = it.keep(&finished).await.message;

    let taken = json!({ "extra": "redirect_uri=https%3A%2F%2Fevil.example" });
    let refused = it.start_at(&it.server, "more", taken).await;
    assert_refused(&refused, "extra sign-in parameters");

    let again = go(&it.start_again(&mail, json!({})).await);
    for name in ["scope", "access_type", "tenant"] {
        assert_eq!(asked(&again, name), asked(&page, name), "{name}");
    }
    it.proxy.call(&Call::new("mail", "send", "hello")).await;
    let again = go(&it.start_again(&mail, json!({})).await);
    let scope = asked(&again, "scope").unwrap();
    assert_eq!(scope, "read openid write email offline_access");
    assert_ne!(asked(&again, "state"), asked(&page, "state"));
}

#[tokio::test]
async fn new_permissions_replace_the_old_ones_only_after_a_sign_in() {
    let it = Setup::start(Habits {
        scope_for_send: Some("write"),
        ..Habits::default()
    })
    .await;
    it.server
        .lie(json!({ "resource": { "scopes_supported": ["write", "read"] } }))
        .await;
    let set = json!({ "scopes": "read", "extra": "tenant=a" });
    let page = go(&it.start_at(&it.server, "mail", set).await);
    let finished = it.finish(&press(&page, "work").await).await;
    let mail = it.keep(&finished).await.message;
    it.proxy.call(&Call::new("mail", "send", "hello")).await;
    let permissions = async || it.logins().await["mail"]["permissions"].clone();
    let asks_with = async |permissions: &str| {
        let changed = it.start_again(&mail, json!({ "scopes": permissions }));
        let page = go(&changed.await);
        assert_eq!(asked(&page, "tenant"), Some("a".into()));
        (asked(&page, "scope").unwrap(), page)
    };
    assert_eq!(permissions().await, json!(["read", "write"]));

    let (scope, page) = asks_with(" admin\n read").await;
    assert_eq!(scope, "admin read openid email offline_access");
    let refused = it.finish(&press(&page, "work").await).await;
    assert_refused(
        &refused,
        "Change the login's permissions, then sign in again",
    );
    let no = it
        .finish(&press(&asks_with("read").await.1, "no").await)
        .await;
    assert_refused(&no, "said no");
    assert_eq!(permissions().await, json!(["read", "write"]));

    for (typed, asks, then) in [
        ("read", "read openid email offline_access", json!(["read"])),
        (
            " ",
            "write read openid email offline_access",
            json!(["write", "read"]),
        ),
    ] {
        let (scope, page) = asks_with(typed).await;
        assert_eq!(scope, asks);
        let finished = it.finish(&press(&page, "work").await).await;
        assert_eq!(finished.status, 200, "{finished:?}");
        assert_eq!(permissions().await, then);
        let again = go(&it.start_again(&mail, json!({})).await);
        assert_eq!(asked(&again, "scope"), Some(asks.into()));
    }
}

#[tokio::test]
async fn what_a_tool_needs_while_the_page_is_open_is_asked_for_next() {
    let it = Setup::start(Habits {
        scope_for_send: Some("write"),
        who: Who::Nobody,
        ..Habits::default()
    })
    .await;
    let mail = it.add("mail", "work").await;
    let send = Call::new("mail", "send", "hello");
    let needed = async |page: &str| {
        let finished = it.finish(&press(page, "work").await).await;
        assert!(!it.proxy.call(&send).await.worked());
        assert_eq!(it.keep(&finished).await.status, 201, "{finished:?}");
        it.logins().await["mail"]["permissions"].clone()
    };
    let again = async |body: Value| go(&it.start_again(&mail, body).await);

    let page = again(json!({})).await;
    assert_eq!(needed(&page).await, json!(["read", "write"]));
    let page = again(json!({})).await;
    let finished = it.finish(&press(&page, "work").await).await;
    assert_eq!(it.keep(&finished).await.status, 201);
    assert!(it.proxy.call(&send).await.worked());

    it.server.lie(json!({ "scopeForSend": "audit" })).await;
    let page = again(json!({ "scopes": "read" })).await;
    assert_eq!(needed(&page).await, json!(["read", "audit"]));
}

#[tokio::test]
async fn what_another_sign_in_got_meanwhile_is_still_asked_for() {
    let it = Setup::start(Habits {
        scope_for_send: Some("write"),
        ..Habits::default()
    })
    .await;
    let mail = it.add("mail", "work").await;
    let first = go(&it.start_again(&mail, json!({})).await);
    it.proxy.call(&Call::new("mail", "send", "hello")).await;
    assert_eq!(it.sign_in_again(&mail, "work").await.status, 200);
    let finished = it.finish(&press(&first, "work").await).await;
    assert_eq!(finished.status, 200, "{finished:?}");
    assert_eq!(
        it.logins().await["mail"]["permissions"],
        json!(["read", "write"])
    );
}

async fn signs_in_renews_and_gets_more(habits: Habits, registrations: usize) {
    let it = Setup::start(Habits {
        scope_for_send: Some("write"),
        ..habits
    })
    .await;
    let mail = it.add("mail", "work").await;
    it.assert_calls_reach(&[("mail", "work")]).await;
    it.proxy.wait(3601);
    it.assert_calls_reach(&[("mail", "work")]).await;
    assert_eq!(it.server.renewals().await, 1);

    let send = Call::new("mail", "send", "hello");
    assert!(!it.proxy.call(&send).await.worked());
    let again = it.sign_in_again(&mail, "work").await;
    assert_eq!(again.status, 200, "{again:?}");
    let sent = it.proxy.call(&send).await;
    assert!(sent.worked(), "{sent:?}");
    let mut visits = it.server.visits().await;
    visits.retain(|visit| visit.path == "/register");
    assert_eq!(visits.len(), registrations);
}

#[tokio::test]
async fn a_server_that_gives_only_the_scopes_named_while_registering_lets_me_in() {
    let habits = Habits {
        only_registered_scopes: true,
        ..Habits::default()
    };
    signs_in_renews_and_gets_more(habits, 2).await;
}

#[tokio::test]
async fn a_server_that_refuses_to_register_a_scope_lets_me_in() {
    let habits = Habits {
        refuses_to_register_scope: Some("openid"),
        ..Habits::default()
    };
    signs_in_renews_and_gets_more(habits, 4).await;
}

#[tokio::test]
async fn a_server_that_wants_the_client_id_in_the_form_lets_me_in() {
    let habits = Habits {
        gives_secrets: true,
        ..Habits::default()
    };
    signs_in_renews_and_gets_more(habits, 2).await;
}

#[tokio::test]
async fn a_permission_that_the_server_refuses_isnt_asked_for_forever() {
    let it = Setup::start(Habits {
        scope_for_send: Some("write"),
        ..Habits::default()
    })
    .await;
    let set = json!({ "scopes": "read openid" });
    let page = go(&it.start_at(&it.server, "mail", set.clone()).await);
    let finished = it.finish(&press(&page, "work").await).await;
    let mail = it.keep(&finished).await.message;
    let new = go(&it.start_at(&it.server, "more", set).await);
    let needs = async |scope: &str| {
        it.server.lie(json!({ "scopeForSend": scope })).await;
        it.proxy.call(&Call::new("mail", "send", scope)).await;
    };
    let again = async || go(&it.start_again(&mail, json!({})).await);
    let scope_of = |page: &str| asked(page, "scope").unwrap();
    let refused_with = async |page: &str, what_helps: &str| {
        let refused = it.finish(&press(page, "work").await).await;
        assert_refused(&refused, what_helps);
    };
    let works = async |page: &str| {
        let finished = it.finish(&press(page, "work").await).await;
        assert_eq!(finished.status, 200, "{finished:?}");
    };

    needs("write").await;
    let (page, same_page) = (again().await, again().await);
    let with_write = "read openid write email offline_access";
    assert_eq!(scope_of(&page), with_write);
    works(&page).await;

    needs("write admin").await;
    let page = again().await;
    assert!(scope_of(&page).contains("write admin"));
    needs("audit").await;
    refused_with(&page, "Sign in again").await;
    let page = again().await;
    assert!(scope_of(&page).contains("write audit"));
    refused_with(&page, "Sign in again").await;
    it.assert_calls_reach(&[("mail", "work")]).await;
    let page = again().await;
    assert_eq!(scope_of(&page), with_write);
    works(&page).await;

    it.server.lie(json!({ "refusedScope": "write" })).await;
    refused_with(&same_page, "Change the login's permissions").await;
    it.server.lie(json!({ "refusedScope": "read" })).await;
    refused_with(&new, "A new login can ask for others").await;
    assert_eq!(scope_of(&again().await), with_write);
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
async fn a_sign_in_page_counts_more_than_a_tool_list_for_anyone() {
    let anyone_lists_tools = true;
    let it = Setup::start(Habits {
        anyone_lists_tools,
        ..Habits::default()
    })
    .await;
    let checked = it.check().await;
    assert_eq!(checked.message["needs"], "browser", "{checked:?}");
    assert_eq!(checked.message["tools"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn a_sign_in_that_cant_be_used_says_why() {
    let it = Setup::start(Habits::default()).await;
    it.server
        .lie(json!({ "server": { "code_challenge_methods_supported": [] } }))
        .await;
    let checked = it.check().await;
    assert_eq!(checked.message["needs"], "key", "{checked:?}");
    let why = checked.message["why_no_page"].as_str().unwrap();
    assert!(why.contains("stolen code"), "{why}");
    let refused = it.start_at(&it.server, "mail", json!({})).await;
    assert_refused(&refused, "stolen code");
    let mut silent = Url::parse(&it.server.url()).unwrap();
    silent.set_port(Some(1)).unwrap();
    it.server.lie(json!({ "header": silent })).await;
    assert_refused(&it.check().await, "sign-in doesn't answer");
    it.server.lie(json!({})).await;
    assert_eq!(it.check().await.message["why_no_page"], Value::Null);

    let answer = it.answer_for("mail", "work").await;
    it.server.mcp.go_down();
    assert_refused(&it.check().await, "can't be reached");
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
