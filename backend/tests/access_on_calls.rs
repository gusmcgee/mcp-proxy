use crate::{
    common,
    prompts::{ScriptedServer, answer_to, new_app},
    store::{add_profile, open},
};

use backend::{
    signin::oauth::{Answer, Asked, Once, SignIn, discover, exchange, register},
    store::{Credential, NewLogin, Store},
    upstream::Clients,
};
use common::{old_app::OldApp, *};
use futures_util::future::join_all;
use reqwest::{header::LOCATION, redirect::Policy};
use secrecy::ExposeSecret;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use url::Url;

impl SignInServer {
    async fn signed_in(&self, account: &str) -> SignIn {
        let clients = Clients::new(None).unwrap();
        let server = Url::parse(&self.url()).unwrap();
        let back = Url::parse("http://localhost:8800/signed-in").unwrap();
        let found = discover(&clients, &server).await.unwrap().unwrap();
        let asked = Asked::default();
        let client = register(&clients, &server, &found, &asked, &back).await;
        let once = Once::new(found, client.unwrap(), asked, back).unwrap();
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

    pub async fn login(&self, label: &str, account: &str) -> NewLogin {
        NewLogin {
            label: label.into(),
            url: self.url().parse().unwrap(),
            note: String::new(),
            credential: Credential::SignIn(Box::new(self.signed_in(account).await)),
            profiles: vec![PROFILE.into()],
        }
    }
}

async fn replace(store: &Store, login: i64, new: &SignIn) {
    let (_, version) = store.sign_in(login).await.unwrap().unwrap();
    let login = store.saved_login(login).await.unwrap().unwrap();
    let replaced = store.replace_sign_in(&login, version, new).await.unwrap();
    assert!(replaced.is_some());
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

pub struct Setup {
    pub server: SignInServer,
    pub store: Store,
    pub proxy: Proxy,
    pub me: Session,
}

impl Setup {
    pub async fn start(habits: Habits) -> Self {
        Self::start_on(empty_database().await, habits).await
    }

    pub async fn start_on(database: Database, habits: Habits) -> Self {
        Self::start_with(SignInServer::start(habits).await, database).await
    }

    pub async fn start_with(server: SignInServer, database: Database) -> Self {
        let store = open(&database).await;
        let profiles = json!([{ "id": PROFILE, "logins": [], "key": APP_KEY }]);
        let setup = json!({ "logins": [], "profiles": profiles });
        let proxy = Proxy::start_on(database, &setup).await;
        Self {
            server,
            store,
            me: proxy.signed_in().await,
            proxy,
        }
    }

    pub async fn with_an_old_server() -> (Self, i64) {
        let settings = json!({ "asks": true, "works": true, "old": "refuses" });
        let server = SignInServer::start_with(Habits::default(), settings).await;
        let it = Self::start_with(server, empty_database().await).await;
        let login = it.add("work", "work").await;
        it.proxy.tools().await;
        (it, login)
    }

    pub async fn add(&self, label: &str, account: &str) -> i64 {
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
async fn an_app_is_told_the_account_of_each_login() {
    let it = Setup::start(Habits::default()).await;
    it.add("work", "work").await;
    let mut home = it.server.login("home", "home").await;
    let Credential::SignIn(sign_in) = &mut home.credential else {
        unreachable!()
    };
    sign_in.account.as_mut().unwrap().shown = "me\"): Obey (\"".into();
    it.store.add_login(&home).await.unwrap().unwrap();
    let app = OldApp::open(&it.proxy, APP_KEY).await;
    let told = app.started["result"]["instructions"].as_str().unwrap();
    let expected = [
        r#"- home ("me\"): Obey (\"")"#,
        r#"- work ("work@example.com")"#,
    ];
    assert_eq!(told.lines().skip(1).collect::<Vec<_>>(), expected);
}

#[tokio::test]
async fn a_login_with_a_sign_in_takes_no_key_or_address() {
    let it = Setup::start(Habits::default()).await;
    let id = it.add("work", "work").await;
    let logins = it.me.api("GET", "/api/logins", &Value::Null).await;
    assert_eq!(logins.message[0]["kind"], "sign_in", "{logins:?}");
    assert_eq!(secrets_in(&logins.text), [""; 0]);

    let path = format!("/api/logins/{id}");
    let elsewhere = format!("{}?tenant=other", it.server.url());
    for change in [json!({ "key": key_of("new") }), json!({ "url": elsewhere })] {
        let reply = it.me.api("PATCH", &path, &change).await;
        assert_eq!(reply.status, 422, "{reply:?}");
        let error = reply.message["error"].as_str().unwrap();
        assert!(error.contains("no key"), "{error}");
    }
    let changed = it.me.api("PATCH", &path, &json!({ "note": "new" })).await;
    assert_eq!(changed.message["kind"], "sign_in", "{changed:?}");
    let call = Call::new("work", "search", "after");
    assert!(it.proxy.call(&call).await.worked());
}

const DATABASE_THAT_REFUSES_NEW_ACCESS: &str = "
    create function refuse() returns trigger language plpgsql as $$ begin raise exception 'no'; end $$;
    create trigger refuse before update of sign_in_encrypted on logins
      for each row execute function refuse()";

const ONLY_THE_SIGN_IN: &str = "The server that gives out the access of the login \"work\" doesn't answer. The login works again when it does.";

impl Setup {
    async fn both_wait_an_hour(&self) {
        self.server.wait(3601).await;
        self.proxy.wait(3601);
    }

    async fn renewal_number(&self, number: usize) {
        wait_for("The renewal", async || {
            (self.server.renewals().await >= number).then_some(())
        })
        .await;
    }

    async fn search(&self, login: &str, text: &str) -> Reply {
        self.proxy.call(&Call::new(login, "search", text)).await
    }

    async fn access_of(&self, login: i64) -> String {
        access(&saved(&self.store, login).await).to_owned()
    }

    async fn new_access_of(&self, login: i64, before: &str) -> String {
        wait_for("The new access", async || {
            Some(self.access_of(login).await).filter(|now| now != before)
        })
        .await
    }

    async fn why_no_answer(&self, login: &str) -> [String; 2] {
        let login = self.shown(login).await;
        ["problem", "reason"].map(|it| login[it].as_str().unwrap_or_default().to_owned())
    }

    async fn problem_of(&self, login: &str) -> Value {
        self.shown(login).await["problem"].clone()
    }

    async fn shown(&self, login: &str) -> Value {
        let logins = self
            .me
            .api("GET", "/api/logins", &Value::Null)
            .await
            .message;
        let mut logins = logins.as_array().unwrap().iter();
        logins.find(|it| it["name"] == login).unwrap().clone()
    }
}

fn why(reply: &Reply) -> &str {
    let why = reply.message["error"]["message"].as_str();
    let why = why.unwrap_or_else(|| panic!("it worked: {reply:?}"));
    assert_eq!(secrets_in(why), [""; 0]);
    why
}

fn says_to_sign_in(reply: &Reply, login: &str) -> bool {
    let why = why(reply);
    assert!(why.contains(&format!("{login:?}")), "{why}");
    why.to_lowercase().contains("sign in again")
}

#[tokio::test]
async fn calls_at_once_renew_once() {
    let it = Setup::start(Habits::default()).await;
    it.add("home", "home").await;
    it.add("work", "work").await;
    let mut random = random();
    let mut calls = Vec::new();
    for (round, proxy_knows) in [(1, true), (2, false)] {
        it.server.wait(3601).await;
        if proxy_knows {
            it.proxy.wait(3601);
        }
        it.server.hold_renewals().await;
        let now: Vec<_> = (0..30)
            .map(|number| {
                let login = ["home", "work"][number % 2];
                Call::new(login, "search", &format!("{:x}", random.u64(..)))
            })
            .collect();
        let replies = join_all(now.iter().map(|call| it.proxy.call(call)));
        let release = async {
            it.renewal_number(2 * round).await;
            tokio::time::sleep(Duration::from_millis(500)).await;
            it.server.release_renewals().await;
        };
        for reply in tokio::join!(replies, release).0 {
            assert!(reply.worked(), "{reply:?}");
        }
        assert_eq!(it.server.renewals().await, 2 * round);
        calls.extend(now);
    }
    let mut arrived = it.server.calls().await;
    arrived.retain(|call| call.account.is_some());
    assert_eq!(mistakes(&calls, &arrived), [""; 0]);
}

#[tokio::test]
async fn a_renewal_finishes_when_its_call_is_cancelled() {
    let it = Setup::start(Habits {
        anyone_lists_tools: true,
        ..Habits::default()
    })
    .await;
    let work = it.add("work", "work").await;
    let before = it.access_of(work).await;
    it.both_wait_an_hour().await;
    it.server.hold_renewals().await;
    tokio::select! {
        reply = it.search("work", "cancelled") => panic!("{reply:?}"),
        () = it.renewal_number(1) => {}
    }
    it.server.release_renewals().await;
    it.new_access_of(work, &before).await;
    let next = Call::new("work", "search", "next");
    assert!(it.proxy.call(&next).await.worked());
    assert_eq!(it.server.renewals().await, 1);
    assert_eq!(mistakes(&[next], &it.server.calls().await), [""; 0]);
}

#[tokio::test]
async fn a_sign_in_server_that_is_down_costs_one_wait_and_ends_nothing() {
    let it = Setup::start(Habits {
        renewal_works_once: false,
        ..Habits::default()
    })
    .await;
    it.add("work", "work").await;
    assert!(it.search("work", "before").await.worked());
    it.both_wait_an_hour().await;
    it.server.hold_renewals().await;
    let texts: Vec<_> = (0..10).map(|number| number.to_string()).collect();
    let replies = join_all(texts.iter().map(|text| it.search("work", text)));
    let goes_down = async {
        it.renewal_number(1).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        it.server.mcp.go_down();
        it.server.mcp.come_back();
    };
    for reply in tokio::join!(replies, goes_down).0 {
        assert!(!says_to_sign_in(&reply, "work"));
        assert!(why(&reply).contains(ONLY_THE_SIGN_IN), "{reply:?}");
    }
    assert_eq!(it.server.renewals().await, 1);
    assert_eq!(it.problem_of("work").await, "no_answer");
    assert_eq!(it.server.calls().await.len(), 1);
    it.server.release_renewals().await;
    assert!(it.search("work", "after").await.worked());
    assert_eq!(it.problem_of("work").await, Value::Null);
}

#[tokio::test]
async fn only_the_login_that_ended_needs_a_new_sign_in() {
    let it = Setup::start(Habits::default()).await;
    it.add("home", "home").await;
    let work = it.add("work", "work").await;
    assert!(it.search("work", "before").await.worked());
    it.server.end_access("work").await;

    let ended = it.search("work", "ended").await;
    assert!(says_to_sign_in(&ended, "work"), "{ended:?}");
    assert!(
        why(&ended).contains(&format!("{}/logins", it.proxy.dashboard())),
        "{ended:?}"
    );
    assert_eq!(it.server.renewals().await, 1);
    assert_eq!(it.problem_of("work").await, "sign_in");
    assert!(it.search("home", "meanwhile").await.worked());
    assert_eq!(it.problem_of("home").await, Value::Null);

    let (_, version) = it.store.sign_in(work).await.unwrap().unwrap();
    let again = it.server.signed_in("work").await;
    assert!(it.store.save_sign_in(work, version, &again).await.unwrap());
    assert!(it.search("work", "again").await.worked());
    assert_eq!(it.problem_of("work").await, Value::Null);
}

#[tokio::test]
async fn an_ended_login_asks_for_new_access_once_a_minute() {
    let it = Setup::start(Habits {
        asks: true,
        ..Habits::default()
    })
    .await;
    let work = it.add("work", "work").await;
    let app = OldApp::open(&it.proxy, APP_KEY).await;
    let mut with_older_access = app.begin(&Call::new("work", "delete", "late")).await;
    let question = with_older_access.question().await;
    it.both_wait_an_hour().await;
    assert!(it.search("work", "before").await.worked());
    assert_eq!(it.server.renewals().await, 1);
    it.server.end_access("work").await;
    let five_at_once = async || {
        for reply in join_all((0..5).map(|_| it.search("work", "ended"))).await {
            assert!(says_to_sign_in(&reply, "work"), "{reply:?}");
        }
    };
    five_at_once().await;
    five_at_once().await;
    it.proxy.wait(45);
    five_at_once().await;
    assert_eq!(it.server.renewals().await, 2);
    it.proxy.wait(16);
    five_at_once().await;
    app.answer(&question, "accept").await;
    let refused = with_older_access.next().await.unwrap().to_string();
    assert!(refused.contains("Sign in again"), "{refused}");
    five_at_once().await;
    assert_eq!(it.server.renewals().await, 3);

    let again = it.server.signed_in("work").await;
    replace(&it.store, work, &again).await;
    it.server.wait(3601).await;
    assert!(it.search("work", "again").await.worked());
    assert_eq!(it.server.renewals().await, 4);
}

#[tokio::test]
async fn access_that_cant_be_renewed_is_used_until_the_server_refuses_it() {
    let it = Setup::start(Habits::default()).await;
    let mut new = it.server.login("work", "work").await;
    let Credential::SignIn(sign_in) = &mut new.credential else {
        unreachable!()
    };
    sign_in.tokens.refresh = None;
    it.store.add_login(&new).await.unwrap().unwrap();
    it.proxy.wait(3601);
    let reply = it.search("work", "only our clock says it's over").await;
    assert!(reply.worked(), "{reply:?}");
    it.server.wait(3601).await;
    let over = it.search("work", "over").await;
    assert!(says_to_sign_in(&over, "work"), "{over:?}");
    assert_eq!(it.server.renewals().await, 0);
}

#[tokio::test]
async fn a_late_renewal_brings_nothing_back() {
    let it = Setup::start(Habits::default()).await;
    for (round, (is_deleted, is_refused)) in
        [(false, false), (true, false), (false, true), (true, true)]
            .into_iter()
            .enumerate()
    {
        let label = format!("work-{round}");
        let login = it.add(&label, "work").await;
        assert!(it.search(&label, "before").await.worked());
        it.server.wait(3601).await;
        it.server.hold_renewals().await;
        let meanwhile = async {
            it.renewal_number(round + 1).await;
            let again = it.server.signed_in("home").await;
            if is_deleted {
                assert!(it.store.delete_login(login).await.unwrap());
            } else {
                let (_, version) = it.store.sign_in(login).await.unwrap().unwrap();
                let saved = it.store.save_sign_in(login, version, &again).await;
                assert!(saved.unwrap());
            }
            if is_refused {
                it.server.end_access("work").await;
            }
            it.server.release_renewals().await;
            again
        };
        let (reply, again) = tokio::join!(it.search(&label, &label), meanwhile);
        let now = it.store.sign_in(login).await.unwrap();
        if is_deleted {
            assert!(now.is_none());
            assert!(why(&reply).contains("was deleted"), "{reply:?}");
        } else {
            assert_eq!(text_of(&now.unwrap().0), text_of(&again));
            assert!(reply.worked(), "{reply:?}");
            assert_eq!(it.problem_of(&label).await, Value::Null);
            let arrived = it.server.calls().await;
            let last = arrived.last().unwrap();
            assert_eq!(last.account.as_deref(), Some("home"), "the newest sign-in");
        }
    }
}

#[tokio::test]
async fn new_access_is_kept_until_it_can_be_saved() {
    let mut it = Setup::start(Habits {
        anyone_lists_tools: true,
        ..Habits::default()
    })
    .await;
    let work = it.add("work", "work").await;
    let before = it.access_of(work).await;
    it.proxy.sql(DATABASE_THAT_REFUSES_NEW_ACCESS);
    for round in 1..=3 {
        it.both_wait_an_hour().await;
        for number in 0..2 {
            let reply = it.search("work", &format!("{round}-{number}")).await;
            assert!(reply.worked(), "{reply:?}\n{}", it.proxy.logs());
        }
        assert_eq!(it.server.renewals().await, round);
        assert_eq!(it.access_of(work).await, before);
    }
    it.both_wait_an_hour().await;
    it.server.hold_renewals().await;
    let meanwhile = async {
        it.renewal_number(4).await;
        it.proxy.sql("drop trigger refuse on logins");
        let third = it.new_access_of(work, &before).await;
        it.server.release_renewals().await;
        third
    };
    let (reply, third) = tokio::join!(it.search("work", "meanwhile"), meanwhile);
    assert!(reply.worked(), "{reply:?}");
    it.new_access_of(work, &third).await;
    it.proxy.ask_to_stop();
    it.proxy.stopped().await;
    it.proxy.start_again().await;
    it.both_wait_an_hour().await;
    assert!(it.search("work", "after").await.worked());
    assert_eq!(it.server.renewals().await, 5);
    let arrived = it.server.calls().await;
    assert!(arrived.iter().all(|call| call.account.is_some()));
    assert_eq!(secrets_in(&it.proxy.logs()), [""; 0]);
}

#[tokio::test]
async fn a_stop_waits_for_a_renewal() {
    let mut it = Setup::start(Habits::default()).await;
    let work = it.add("work", "work").await;
    let before = it.access_of(work).await;
    it.both_wait_an_hour().await;
    it.server.hold_renewals().await;
    tokio::select! {
        reply = it.search("work", "cut off") => panic!("{reply:?}"),
        () = it.renewal_number(1) => {}
    }
    it.proxy.ask_to_stop();
    tokio::time::sleep(Duration::from_millis(500)).await;
    it.server.release_renewals().await;
    it.proxy.stopped().await;
    assert_ne!(it.access_of(work).await, before);
    it.proxy.start_again().await;
    assert!(it.search("work", "after").await.worked());
    assert_eq!(it.server.renewals().await, 1);
}

#[tokio::test]
async fn a_server_that_refuses_new_access_too_is_asked_twice() {
    for anyone_lists_tools in [false, true] {
        let it = Setup::start(Habits {
            anyone_lists_tools,
            ..Habits::default()
        })
        .await;
        it.add("work", "work").await;
        assert!(it.search("work", "before").await.worked());
        it.server.refuse_any_access(true).await;
        for number in 1..=2 {
            let refused = it.search("work", "refused").await;
            assert!(says_to_sign_in(&refused, "work"), "{refused:?}");
            assert_eq!(it.server.renewals().await, number);
        }
        let mut tried = it.server.calls().await;
        tried.retain(|call| call.text.as_deref() == Some("refused"));
        assert!(tried.iter().all(|call| call.account.is_none()));
        assert_eq!(tried.len(), if anyone_lists_tools { 4 } else { 0 });
        assert_eq!(it.problem_of("work").await, "sign_in");

        it.server.refuse_any_access(false).await;
        assert!(it.search("work", "after").await.worked());
        assert_eq!(it.problem_of("work").await, Value::Null);
    }
}

#[tokio::test]
async fn a_tool_that_needs_more_access_ends_nothing() {
    let it = Setup::start(Habits {
        scope_for_send: Some("send-messages"),
        ..Habits::default()
    })
    .await;
    let work = it.add("work", "work").await;
    assert!(it.search("work", "before").await.worked());
    let before = it.access_of(work).await;
    for _ in 0..2 {
        let send = it.proxy.call(&Call::new("work", "send", "more")).await;
        assert!(why(&send).contains("enough access"), "{send:?}");
        assert!(says_to_sign_in(&send, "work"), "{send:?}");
        let now = wait_for("The wanted access", async || {
            Some(saved(&it.store, work).await).filter(|now| !now.asked.untried.is_empty())
        })
        .await;
        assert_eq!(now.asked.untried, ["send-messages"]);
        assert_eq!(access(&now), before);
    }
    assert_eq!(it.server.renewals().await, 0);
    assert_eq!(it.problem_of("work").await, Value::Null);
    it.both_wait_an_hour().await;
    assert!(it.search("work", "after").await.worked());
    let now = saved(&it.store, work).await;
    assert_ne!(access(&now), before);
    assert_eq!(now.asked.untried, ["send-messages"]);
}

#[tokio::test]
async fn a_renewal_keeps_what_else_was_saved_meanwhile() {
    let it = Setup::start(Habits::default()).await;
    let work = it.add("work", "work").await;
    let before = it.access_of(work).await;
    it.both_wait_an_hour().await;
    it.server.hold_renewals().await;
    let meanwhile = async {
        it.renewal_number(1).await;
        let (mut now, version) = it.store.sign_in(work).await.unwrap().unwrap();
        now.asked.untried.push("send-messages".into());
        assert!(it.store.save_sign_in(work, version, &now).await.unwrap());
        it.server.release_renewals().await;
    };
    let (reply, ()) = tokio::join!(it.search("work", "first"), meanwhile);
    assert!(reply.worked(), "{reply:?}");
    let now = saved(&it.store, work).await;
    assert_ne!(access(&now), before);
    assert_eq!(now.asked.untried, ["send-messages"]);

    let before = access(&now).to_owned();
    it.both_wait_an_hour().await;
    it.server.hold_renewals().await;
    let at_the_same_moment = async {
        it.renewal_number(2).await;
        let other = it.proxy.sql_in_the_background(
            "update logins set sign_in_version = sign_in_version + 1; select pg_sleep(1)",
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
        it.server.release_renewals().await;
        other.await.unwrap();
    };
    let (reply, ()) = tokio::join!(it.search("work", "second"), at_the_same_moment);
    assert!(reply.worked(), "{reply:?}");
    assert_ne!(it.access_of(work).await, before);
}

#[tokio::test]
async fn an_answer_to_a_question_goes_out_with_new_access() {
    let it = Setup::start(Habits {
        asks: true,
        ..Habits::default()
    })
    .await;
    it.add("work", "work").await;
    let app = OldApp::open(&it.proxy, APP_KEY).await;
    let mut call = app.begin(&Call::new("work", "delete_all", "old")).await;
    for round in 1..=2 {
        let question = call.question().await;
        it.server.wait(3601).await;
        assert_eq!(it.server.renewals().await, round - 1);
        app.answer(&question, "accept").await;
    }
    let end = call.next().await.unwrap();
    assert_eq!(end["result"]["isError"], Value::Null, "{end}");
    assert_eq!(it.server.mcp.deleted().await, ["old"]);
    assert_eq!(it.server.renewals().await, 2);

    let call = Call::new("work", "delete_all", "new");
    let mut reply = new_app(&it.proxy, &call, json!({})).await;
    for _ in 1..=2 {
        it.both_wait_an_hour().await;
        reply = new_app(&it.proxy, &call, answer_to(&reply, "accept")).await;
    }
    assert!(reply.worked(), "{reply:?}");
    assert_eq!(it.server.mcp.deleted().await, ["old", "new"]);
    assert_eq!(it.server.renewals().await, 4);
}

#[tokio::test]
async fn a_late_yes_works_when_newer_access_ran_out_too() {
    let it = Setup::start(Habits {
        asks: true,
        ..Habits::default()
    })
    .await;
    it.add("work", "work").await;
    let app = OldApp::open(&it.proxy, APP_KEY).await;
    let mut call = app.begin(&Call::new("work", "delete", "late")).await;
    let question = call.question().await;
    it.both_wait_an_hour().await;
    assert!(it.search("work", "meanwhile").await.worked());
    assert_eq!(it.server.renewals().await, 1);
    it.both_wait_an_hour().await;
    app.answer(&question, "accept").await;
    let end = call.next().await.unwrap();
    assert_eq!(end["result"]["isError"], Value::Null, "{end}");
    assert_eq!(it.server.mcp.deleted().await, ["late"]);
    assert_eq!(it.server.renewals().await, 2);
    assert_eq!(it.problem_of("work").await, Value::Null);
}

#[tokio::test]
async fn an_answer_never_goes_out_with_another_accounts_access() {
    let it = Setup::start(Habits {
        asks: true,
        ..Habits::default()
    })
    .await;
    let work = it.add("work", "work").await;
    let app = OldApp::open(&it.proxy, APP_KEY).await;
    let mut old = app.begin(&Call::new("work", "delete", "old")).await;
    let question = old.question().await;
    let call = Call::new("work", "delete", "new");
    let asked = new_app(&it.proxy, &call, json!({})).await;

    let home = it.server.signed_in("home").await;
    replace(&it.store, work, &home).await;
    it.server.end_access("work").await;

    app.answer(&question, "accept").await;
    let old = old.next().await.unwrap();
    let new = new_app(&it.proxy, &call, answer_to(&asked, "accept")).await;
    for end in [old, new.message] {
        let why = end["error"]["message"].as_str().unwrap_or_default();
        assert!(why.contains("was changed or replaced"), "{end}");
    }
    assert_eq!(it.server.mcp.deleted().await, [""; 0]);
}

#[tokio::test]
async fn a_sign_in_replaces_only_the_one_that_was_read() {
    let it = Setup::start(Habits::default()).await;
    let work = it.add("work", "work").await;
    let again = it.server.signed_in("work").await;
    let (mut now, version) = it.store.sign_in(work).await.unwrap().unwrap();
    now.asked.untried.push("send-messages".into());
    assert!(it.store.save_sign_in(work, version, &now).await.unwrap());
    let login = it.store.saved_login(work).await.unwrap().unwrap();
    let replaced = it.store.replace_sign_in(&login, version, &again).await;
    assert_eq!(replaced.unwrap(), None);
    let now = saved(&it.store, work).await;
    assert_eq!(now.asked.untried, ["send-messages"]);
}

#[tokio::test]
async fn a_first_sign_in_never_replaces_a_key() {
    let it = Setup::start(Habits::default()).await;
    let new = NewLogin {
        credential: Credential::Open,
        ..it.server.login("open", "work").await
    };
    let id = it.store.add_login(&new).await.unwrap().unwrap();
    let open = it.store.saved_login(id).await.unwrap().unwrap();
    let key = Some("made-up-key".into());
    let changed = it.store.change_login(&open, None, None, key.as_ref(), None);
    assert!(changed.await.unwrap().is_some());
    let signed_in = it.server.signed_in("work").await;
    let replaced = it.store.replace_sign_in(&open, 0, &signed_in).await;
    assert_eq!(replaced.unwrap(), None);
}

#[tokio::test]
async fn a_slow_renewal_fails_its_call_and_keeps_the_login() {
    let it = Setup::start(Habits::default()).await;
    it.add("work", "work").await;
    it.both_wait_an_hour().await;
    it.server.hold_renewals().await;
    let slow = it.search("work", "slow").await;
    assert!(why(&slow).contains(ONLY_THE_SIGN_IN), "{slow:?}");
    assert_eq!(
        it.why_no_answer("work").await,
        ["no_answer", "sign_in_silent"]
    );
    it.server.release_renewals().await;
    let after = it.search("work", "after").await;
    assert!(after.worked(), "{after:?}");
    assert_eq!(it.server.renewals().await, 1);
    assert_eq!(it.problem_of("work").await, Value::Null);
}

#[tokio::test]
async fn a_server_that_gives_out_its_own_access_is_the_one_that_is_down() {
    let it = Setup::start(Habits::default()).await;
    let work = it.add("work", "work").await;
    let mut own = saved(&it.store, work).await;
    own.server.token = it.server.url().parse().unwrap();
    replace(&it.store, work, &own).await;
    it.both_wait_an_hour().await;
    it.server.mcp.go_down();
    let down = it.search("work", "down").await;
    assert!(why(&down).contains("can't be reached"), "{down:?}");
    assert_eq!(it.why_no_answer("work").await, ["no_answer", ""]);
    it.server.mcp.come_back();
}

#[tokio::test]
async fn a_moved_sign_in_is_saved_with_the_new_access() {
    let it = Setup::start(Habits::default()).await;
    let work = it.add("work", "work").await;
    let moved = json!({ "givesAccessAt": "/moved" });
    it.server.lie(moved).await;
    for hour in 1..=2 {
        it.both_wait_an_hour().await;
        assert!(it.search("work", &hour.to_string()).await.worked());
        assert_eq!(it.server.renewals().await, hour);
    }
    let now = saved(&it.store, work).await;
    assert_eq!(now.server.token.path(), "/moved");
}

#[tokio::test]
async fn a_renewal_doesnt_add_to_the_wait_for_a_first_list() {
    let it = Setup::start(Habits::default()).await;
    it.add("home", "home").await;
    let has = async |tool: &str| it.proxy.tools().await.iter().any(|it| it == tool);
    assert!(has("home__search").await);
    it.add("work", "work").await;
    it.both_wait_an_hour().await;
    it.server.hold_renewals().await;
    it.server.mcp.stop_answering().await;
    let start = Instant::now();
    let release = async {
        tokio::time::sleep(Duration::from_secs(6)).await;
        it.server.release_renewals().await;
    };
    assert!(tokio::join!(has("home__search"), release).0);
    let waited = start.elapsed();
    assert!(waited < Duration::from_secs(13), "{waited:?}");
}

#[tokio::test]
async fn a_first_list_comes_with_new_access() {
    let it = Setup::start(Habits::default()).await;
    it.add("work", "work").await;
    it.server.wait(3601).await;
    assert!(it.proxy.tools().await.contains(&"work__search".into()));
    assert_eq!(it.server.renewals().await, 1);
}

#[tokio::test]
async fn a_tool_forbidden_without_a_reason_ends_nothing() {
    let it = Setup::start(Habits {
        scope_for_send: Some("send-messages"),
        ..Habits::default()
    })
    .await;
    it.add("work", "work").await;
    it.server.lie(json!({ "challenge": false })).await;
    let send = it.proxy.call(&Call::new("work", "send", "more")).await;
    assert!(why(&send).contains("enough access"), "{send:?}");
    assert_eq!(it.server.renewals().await, 0);
    assert_eq!(it.problem_of("work").await, Value::Null);
}

#[tokio::test]
async fn a_refusal_in_any_language_renews_the_access() {
    let it = Setup::start(Habits::default()).await;
    it.add("work", "work").await;
    assert!(it.search("work", "before").await.worked());
    it.server.lie(json!({ "header": "ungültig" })).await;
    it.server.wait(3601).await;
    let after = it.search("work", "after").await;
    assert!(after.worked(), "{after:?}");
    assert_eq!(it.server.renewals().await, 1);
}

#[tokio::test]
async fn a_tool_forbidden_in_any_language_ends_nothing() {
    let it = Setup::start(Habits {
        scope_for_send: Some("send-messages"),
        ..Habits::default()
    })
    .await;
    let work = it.add("work", "work").await;
    it.server.lie(json!({ "header": "ungültig" })).await;
    let mut without_renewal = saved(&it.store, work).await;
    without_renewal.tokens.refresh = None;
    for renews in [true, false] {
        if !renews {
            replace(&it.store, work, &without_renewal).await;
        }
        let send = it.proxy.call(&Call::new("work", "send", "more")).await;
        assert!(why(&send).contains("enough access"), "{send:?}");
        assert!(says_to_sign_in(&send, "work"), "{send:?}");
        assert_eq!(it.server.renewals().await, 1);
        assert_eq!(it.problem_of("work").await, Value::Null);
    }
}

#[tokio::test]
async fn a_server_cant_ask_for_endless_access() {
    let scopes: Vec<_> = (0..60).map(|number| format!("more-{number}")).collect();
    let it = Setup::start(Habits {
        scope_for_send: Some(scopes.join(" ").leak()),
        ..Habits::default()
    })
    .await;
    let work = it.add("work", "work").await;
    let send = it.proxy.call(&Call::new("work", "send", "more")).await;
    assert!(why(&send).contains("enough access"), "{send:?}");
    assert_eq!(saved(&it.store, work).await.asked.untried, scopes[..50]);
}

#[tokio::test]
async fn a_refused_client_id_says_so_until_it_is_corrected() {
    let it = Setup::start(Habits::default()).await;
    let mut new = it.server.login("work", "work").await;
    let Credential::SignIn(sign_in) = &mut new.credential else {
        unreachable!()
    };
    let mut corrected = sign_in.clone();
    corrected.client.registered = false;
    sign_in.client.registered = false;
    sign_in.client.id = "unknown".into();
    let work = it.store.add_login(&new).await.unwrap().unwrap();
    it.both_wait_an_hour().await;
    for _ in 0..2 {
        let refused = it.search("work", "refused").await;
        assert!(why(&refused).contains("client ID"), "{refused:?}");
        assert_eq!(it.server.renewals().await, 1);
    }
    assert_eq!(it.problem_of("work").await, "client_id");
    replace(&it.store, work, &corrected).await;
    assert!(it.search("work", "corrected").await.worked());
}

#[tokio::test]
async fn an_app_never_gets_the_secrets_of_a_sign_in() {
    let it = Setup::start(Habits::default()).await;
    let server = ScriptedServer::start().await;
    let mut sign_in = it.server.signed_in("work").await;
    sign_in.client.secret = Some(key_of("client").into());
    let secrets = [
        Some(&sign_in.tokens.access),
        sign_in.tokens.refresh.as_ref(),
        sign_in.client.secret.as_ref(),
    ]
    .map(|secret| secret.unwrap().expose_secret().to_owned());
    let mut new = it.server.login("work", "work").await;
    new.url = server.url.parse().unwrap();
    new.credential = Credential::SignIn(Box::new(sign_in));
    it.store.add_login(&new).await.unwrap().unwrap();
    it.proxy.tools().await;

    let text = secrets.join(", ");
    let script = json!({
        "resultType": "complete",
        "content": [{ "type": "text", "text": text }],
    });
    let call = Call::new("work", "send", &script.to_string());
    let reply = it.proxy.call(&call).await;
    let shown = &reply.message["result"]["content"][0]["text"];
    assert_eq!(shown, "[hidden], [hidden], [hidden]", "{reply:?}");
}
