use crate::{
    common,
    store::{add_profile, open},
};

use backend::{
    signin::oauth::{Answer, Asked, Once, SignIn, discover, exchange, register},
    store::{Credential, NewLogin, Store},
    upstream::Clients,
};
use common::*;
use futures_util::future::join_all;
use reqwest::{header::LOCATION, redirect::Policy};
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use std::collections::HashMap;
use url::Url;

impl SignInServer {
    async fn signed_in(&self, account: &str) -> SignIn {
        let clients = Clients::new(None).unwrap();
        let server = Url::parse(&self.url()).unwrap();
        let back = Url::parse("http://localhost:8800/signed-in").unwrap();
        let found = discover(&clients, &server).await.unwrap().unwrap();
        let client = register(&clients, &server, &found, &back).await.unwrap();
        let once = Once::new(found, client, Asked::default(), back).unwrap();
        let browser = reqwest::Client::builder().redirect(Policy::none());
        let pressed = format!("press={account}&password={SERVER_PASSWORD}");
        let page = browser.build().unwrap().post(once.page()).body(pressed);
        let page = page.send().await.unwrap();
        let back = Url::parse(page.headers()[LOCATION].to_str().unwrap()).unwrap();
        let said: HashMap<_, _> = back.query_pairs().into_owned().collect();
        let answer = Answer {
            code: said.get("code").cloned(),
            error: None,
            issuer: said.get("iss").cloned(),
        };
        exchange(&clients, &server, &once, &answer).await.unwrap()
    }

    async fn login(&self, label: &str, account: &str) -> NewLogin {
        NewLogin {
            label: label.into(),
            url: self.url().parse().unwrap(),
            note: String::new(),
            credential: Credential::SignIn(Box::new(self.signed_in(account).await)),
            profiles: vec![PROFILE.into()],
        }
    }
}

async fn saved(store: &Store, login: i64) -> SignIn {
    store.sign_in(login).await.unwrap().unwrap().0
}

fn access(sign_in: &SignIn) -> &str {
    sign_in.tokens.access.expose_secret()
}

fn with_access(sign_in: &SignIn, access: &str) -> SignIn {
    let mut changed = sign_in.clone();
    changed.tokens.access = key_of(access).into();
    changed
}

fn text_of(sign_in: &SignIn) -> String {
    serde_json::to_string(sign_in).unwrap()
}

#[tokio::test]
async fn a_sign_in_is_saved_whole_and_sealed() {
    let server = SignInServer::start(Habits::default()).await;
    let database = empty_database().await;
    let store = open(&database).await;
    add_profile(&store, PROFILE, &[]).await;
    let mut ids = Vec::new();
    let mut expected = Vec::new();
    for account in ["home", "work"] {
        let new = server.login(account, account).await;
        ids.push(store.add_login(&new).await.unwrap().unwrap());
        let Credential::SignIn(sign_in) = new.credential else {
            unreachable!()
        };
        expected.push(text_of(&sign_in));
    }
    assert_ne!(expected[0], expected[1]);

    let logins = store.logins(PROFILE).await.unwrap();
    for (index, login) in logins.iter().enumerate() {
        let Credential::SignIn(sign_in) = &login.credential else {
            panic!("{} has no sign-in", login.label)
        };
        assert_eq!(text_of(sign_in), expected[index]);
        assert_eq!(text_of(&saved(&store, ids[index]).await), expected[index]);
    }
    let stored = database.stored();
    assert!(stored.contains("work"));
    assert_eq!(secrets_in(&stored), [""; 0]);
    assert!(!stored.contains("work@example.com"), "{stored}");

    database.sql(
        "update logins set sign_in_encrypted = (select sign_in_encrypted from logins where label = 'work')
         where label = 'home'",
    );
    let error = format!("{:?}", store.logins(PROFILE).await.err().unwrap());
    assert!(error.contains("home"), "{error}");
    assert_eq!(secrets_in(&error), [""; 0]);
}

#[tokio::test]
async fn a_late_answer_never_replaces_a_newer_sign_in() {
    let server = SignInServer::start(Habits::default()).await;
    let store = open(&empty_database().await).await;
    add_profile(&store, PROFILE, &[]).await;
    let add = async |label| {
        let new = server.login(label, label).await;
        store.add_login(&new).await.unwrap().unwrap()
    };
    let [work, home] = [add("work").await, add("home").await];
    let others = text_of(&saved(&store, home).await);

    let mut random = random();
    for round in 0..10 {
        let (now, version) = store.sign_in(work).await.unwrap().unwrap();
        let names: Vec<_> = (0..random.usize(2..6))
            .map(|number| format!("{round}-{number}-{:x}", random.u32(..)))
            .collect();
        let saves = names.iter().map(|name| {
            let (store, new) = (&store, with_access(&now, name));
            async move { store.save_sign_in(work, version, &new).await.unwrap() }
        });
        let worked = join_all(saves).await;
        let winners: Vec<_> = worked.iter().zip(&names).filter(|(it, _)| **it).collect();
        assert_eq!(winners.len(), 1, "{worked:?}");
        let (new, new_version) = store.sign_in(work).await.unwrap().unwrap();
        assert_eq!(access(&new), key_of(winners[0].1));
        assert_ne!(new_version, version);
        let late = with_access(&now, "late");
        assert!(!store.save_sign_in(work, version, &late).await.unwrap());
        assert_eq!(text_of(&saved(&store, work).await), text_of(&new));
    }
    assert_eq!(text_of(&saved(&store, home).await), others);

    let (now, version) = store.sign_in(work).await.unwrap().unwrap();
    assert!(store.delete_login(work).await.unwrap());
    assert!(!store.save_sign_in(work, version, &now).await.unwrap());
    assert!(store.sign_in(work).await.unwrap().is_none());
    assert_eq!(store.logins(PROFILE).await.unwrap().len(), 1);
}

struct Setup {
    server: SignInServer,
    store: Store,
    proxy: Proxy,
}

impl Setup {
    async fn start(habits: Habits) -> Self {
        let server = SignInServer::start(habits).await;
        let database = empty_database().await;
        let store = open(&database).await;
        let profiles = json!([{ "id": PROFILE, "logins": [], "key": APP_KEY }]);
        let setup = json!({ "logins": [], "profiles": profiles });
        let proxy = Proxy::start_on(database, &setup).await;
        Self {
            server,
            store,
            proxy,
        }
    }

    async fn add(&self, label: &str, account: &str) -> i64 {
        let new = self.server.login(label, account).await;
        self.store.add_login(&new).await.unwrap().unwrap()
    }
}

#[tokio::test]
async fn each_call_goes_out_with_its_own_logins_access() {
    let it = Setup::start(Habits::default()).await;
    it.add("home", "home").await;
    it.add("work", "work").await;
    let mut random = random();
    let calls: Vec<_> = (0..30)
        .map(|_| {
            let login = random.choice(["home", "work"]).unwrap();
            Call::new(login, "search", &format!("{:x}", random.u64(..)))
        })
        .collect();
    for reply in join_all(calls.iter().map(|call| it.proxy.call(call))).await {
        assert!(reply.worked(), "{reply:?}");
    }
    assert_eq!(mistakes(&calls, &it.server.calls().await), [""; 0]);
}

#[tokio::test]
async fn a_login_with_a_sign_in_takes_no_key_or_address() {
    let it = Setup::start(Habits::default()).await;
    let id = it.add("work", "work").await;
    let me = it.proxy.signed_in().await;
    let logins = me.api("GET", "/api/logins", &Value::Null).await;
    assert_eq!(logins.message[0]["kind"], "sign_in", "{logins:?}");
    assert_eq!(secrets_in(&logins.text), [""; 0]);

    let path = format!("/api/logins/{id}");
    let elsewhere = format!("{}?tenant=other", it.server.url());
    for change in [json!({ "key": key_of("new") }), json!({ "url": elsewhere })] {
        let reply = me.api("PATCH", &path, &change).await;
        assert_eq!(reply.status, 422, "{reply:?}");
        let error = reply.message["error"].as_str().unwrap();
        assert!(error.contains("no key"), "{error}");
    }
    let changed = me.api("PATCH", &path, &json!({ "note": "new" })).await;
    assert_eq!(changed.message["kind"], "sign_in", "{changed:?}");
    let call = Call::new("work", "search", "after");
    assert!(it.proxy.call(&call).await.worked());
}

#[tokio::test]
async fn a_login_with_ended_access_says_to_sign_in_again() {
    let it = Setup::start(Habits::default()).await;
    it.add("home", "home").await;
    it.add("work", "work").await;
    let call = Call::new("work", "search", "a");
    assert!(it.proxy.call(&call).await.worked());
    it.server.end_access("work").await;
    let reply = it.proxy.call(&call).await;
    let expected = format!(
        "The server of the login \"work\" refuses its access. Sign in again in the dashboard, at {}.",
        it.proxy.dashboard()
    );
    assert_eq!(reply.message["error"]["message"], expected, "{reply:?}");
    let marked = "array(select label from logins where problem = 'sign_in') = '{work}'";
    assert!(it.proxy.holds(marked));
}

#[tokio::test]
async fn a_login_that_needs_more_access_says_to_sign_in_again_and_stays_as_it_is() {
    let it = Setup::start(Habits {
        scope_for_send: Some("send"),
        ..Habits::default()
    })
    .await;
    it.add("work", "work").await;
    it.proxy.tools().await;
    it.proxy.turn_on("send");
    let reply = it.proxy.call(&Call::new("work", "send", "a")).await;
    let expected = format!(
        "The login \"work\" doesn't have enough access for this, so nothing was done. \
         Sign in again in the dashboard, at {}, to ask for more.",
        it.proxy.dashboard()
    );
    assert_eq!(reply.message["error"]["message"], expected, "{reply:?}");
    assert!(it.proxy.holds("(select problem from logins) is null"));
}
