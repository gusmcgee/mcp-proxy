use crate::{
    common,
    store::{add_login, new_login},
};

use backend::{
    settings::Settings,
    store::{Credential, LoginInProfile, NewLogin, NotAdded, NotMade, Profile, Store},
    upstream::Speaks,
};
use common::*;
use futures_util::future::join_all;
use rmcp::model::Tool;
use secrecy::SecretBox;
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};

async fn open(database: &Database) -> Store {
    let settings = Settings {
        database_url: database.url().into(),
        key: SecretBox::new(Box::new([7; 32])),
    };
    Store::open(&settings).await.unwrap()
}

#[tokio::test]
async fn a_profile_comes_back_with_its_logins() {
    let database = empty_database().await;
    let store = open(&database).await;
    let garden = store.make_profile("Garden", &[]).await.unwrap().unwrap();
    let attic = store.make_profile("Attic", &[]).await.unwrap().unwrap();
    let ids = [&garden.id, &attic.id];
    for id in ids {
        assert_eq!(id.len(), 22);
        assert!(id.chars().all(|it| it.is_ascii_alphanumeric()), "{id}");
    }
    assert_ne!(garden.id, attic.id);

    let add = async |name: &str, profile: &Profile| {
        let login = NewLogin {
            credential: Credential::Open,
            profiles: vec![profile.id.clone()],
            ..new_login(name)
        };
        store.add_login(&login).await.unwrap().unwrap()
    };
    let b = add("b", &garden).await;
    let a = add("a", &garden).await;
    let c = add("c", &attic).await;
    for login in store.logins(&garden.id).await.unwrap() {
        assert!(matches!(login.credential, Credential::Open) && !login.tools_read);
    }
    let without_a_name = PROFILE;
    let labels = ["a".to_owned()];
    let key = APP_KEY.to_owned().into();
    let added = store.add_profile(without_a_name, &labels, &key);
    added.await.unwrap();

    let expected = [
        (attic.id, "Attic", vec![c]),
        (garden.id, "Garden", vec![a, b]),
        (without_a_name.to_owned(), without_a_name, vec![a]),
    ];
    let all = store.profiles().await.unwrap();
    assert_eq!(all.len(), expected.len());
    for (found, (id, name, logins)) in all.into_iter().zip(expected) {
        let alone = store.profile(&id).await.unwrap().unwrap();
        for profile in [found, alone] {
            assert_eq!((&*profile.id, &*profile.name), (&*id, name));
            let found: Vec<_> = profile.logins.iter().map(|it| it.login).collect();
            assert_eq!(found, logins);
        }
    }
    for unknown in ["", "Garden", "a\0"] {
        assert!(store.profile(unknown).await.unwrap().is_none());
    }
}

#[tokio::test]
async fn a_taken_name_changes_nothing() {
    let database = empty_database().await;
    let store = open(&database).await;
    let garden = store.make_profile("Garden", &[]).await.unwrap().unwrap();
    let attic = store.make_profile("Attic", &[]).await.unwrap().unwrap();
    let taken = store.make_profile("Garden", &[]).await.unwrap().err();
    assert_eq!(taken, Some(NotMade::NameTaken));

    let notes_in = |profile: &Profile| NewLogin {
        profiles: vec![profile.id.clone()],
        ..new_login("notes")
    };
    let notes = store.add_login(&notes_in(&garden)).await.unwrap().unwrap();
    let second = store.add_login(&notes_in(&attic)).await.unwrap();
    assert_eq!(second, Err(NotAdded::NameTaken));

    let all = store.profiles().await.unwrap();
    let logins: Vec<_> = all.into_iter().map(|it| (it.name, it.logins)).collect();
    let kept = LoginInProfile {
        login: notes,
        tools_off: vec![],
    };
    assert_eq!(
        logins,
        [("Attic".into(), vec![]), ("Garden".into(), vec![kept])]
    );
}

#[tokio::test]
async fn a_key_in_a_server_url_isnt_stored_or_shown_in_plain_text() {
    let server = TestServer::open().await;
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    let addresses = [
        format!("{}?api_key={}", server.url(), key_of("query")),
        format!("{}/{}", server.url(), key_of("path")),
    ];
    let mut answers = String::new();
    for (address, name) in addresses.iter().zip(["query", "path"]) {
        let added = add_server(&me, address, name, PROFILE).await;
        assert_eq!(added.status, 201, "{added:?}");
        answers += &added.text;
        let reply = proxy.call(&Call::new(name, "send", name)).await;
        assert!(reply.worked(), "{reply:?}");
    }

    let shown = me.api("GET", "/api/logins", &Value::Null).await;
    let origin = server.url().replace("/mcp", "");
    let logins = shown.message.as_array().unwrap().iter();
    let servers: Vec<_> = logins.map(|it| (&it["name"], &it["server"])).collect();
    let expected = [
        (&json!("path"), &json!(origin)),
        (&json!("query"), &json!(origin)),
    ];
    assert_eq!(servers, expected, "{shown:?}");
    let (stored, logs) = (proxy.stored(), proxy.logs());
    for marker in MARKERS {
        for (place, text) in [
            ("answer", &answers),
            ("page", &shown.text),
            ("database", &stored),
            ("log", &logs),
        ] {
            assert!(!text.contains(marker), "{marker} is in the {place}");
        }
    }
}

async fn start_with_profile() -> Proxy {
    let profile = json!({ "id": PROFILE, "logins": [], "key": APP_KEY });
    Proxy::start_with(&json!({ "logins": [], "profiles": [profile] })).await
}

async fn add_server(me: &Session, url: &str, name: &str, profile: &str) -> Reply {
    let body = json!({ "url": url, "name": name, "note": "", "profiles": [profile] });
    me.api("POST", "/api/logins", &body).await
}

async fn login_names_by_profile(me: &Session) -> Vec<(String, Vec<String>)> {
    let logins = all_logins(me).await;
    let reply = me.api("GET", "/api/profiles", &Value::Null).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let profiles = reply.message.as_array().unwrap().iter().map(|profile| {
        let here = profile["logins"].as_array().unwrap().iter();
        let names = here.map(|here| {
            let login = logins.iter().find(|login| login["id"] == here["login"]);
            text(&login.unwrap()["name"])
        });
        (text(&profile["name"]), names.collect())
    });
    profiles.collect()
}

#[tokio::test]
async fn a_server_without_a_sign_in_gets_no_key() {
    let server = TestServer::open().await;
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    let added = add_server(&me, &server.url(), "notes", PROFILE).await;
    assert_eq!(added.status, 201, "{added:?}");
    let shown = me.api("GET", "/api/profiles", &Value::Null).await;
    let login = json!({ "login": id_of(&me, "notes").await, "tools_off": [] });
    let profile = json!({ "id": PROFILE, "name": PROFILE, "url": proxy.url(), "logins": [login], "apps": [] });
    assert_eq!(shown.message, json!([profile]));

    let call = Call::new("notes", "send", "hello");
    let with_the_apps_own_key = proxy.call(&call).await;
    assert!(
        with_the_apps_own_key.worked(),
        "the server refuses whoever sends it a key: {with_the_apps_own_key:?}"
    );

    let record = server.record().await;
    assert_eq!(record.last().unwrap().text.as_deref(), Some("hello"));
    for request in &record {
        assert_eq!(request.account.as_deref(), Some("open"), "{record:?}");
    }
    let lists = record
        .iter()
        .filter(|request| request.method.as_deref() == Some("tools/list"));
    assert_eq!(lists.count(), 1, "adding it saves its tools: {record:?}");
}

#[tokio::test]
async fn a_refused_server_isnt_added() {
    let locked = TestServer::locked().await;
    let open = TestServer::open().await;
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    for (url, profile, expected) in [
        (locked.url(), PROFILE, "needs a sign-in"),
        (open.url(), "unknown", "profile is gone"),
        (open.url(), "a\0", "profile is gone"),
    ] {
        let reply = add_server(&me, &url, "notes", profile).await;
        assert_eq!(reply.status, 422, "{reply:?}");
        let error = reply.message["error"].as_str().unwrap();
        assert!(error.contains(expected), "{error}");
    }
    assert_eq!(
        login_names_by_profile(&me).await,
        [(PROFILE.to_owned(), vec![])]
    );
    let added = add_server(&me, &open.url(), "notes", PROFILE).await;
    assert_eq!(added.status, 201, "its name isn't free: {added:?}");
}

#[tokio::test]
async fn names_follow_the_rules() {
    let server = TestServer::open().await;
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    let mut random = random();
    let mut names: Vec<String> = (0..150)
        .map(|_| {
            let characters = 0..random.usize(0..=18);
            let choices = ["a", "a", "a", "b", "7", "_", "-", "A", "é", " ", "\n", "\0"];
            let allowed = 7;
            let use_only = if random.u8(0..4) == 0 {
                choices.len()
            } else {
                allowed
            };
            let characters = characters.map(|_| choices[random.usize(..use_only)]);
            characters.collect()
        })
        .collect();
    names.extend(["a".repeat(16), "a".repeat(17), "a__b".into(), "_a_".into()]);

    let mut added = Vec::new();
    for name in names {
        let allowed = (1..=16).contains(&name.len())
            && !name.contains("__")
            && name.chars().all(|it| "ab7_-".contains(it));
        let reply = add_server(&me, &server.url(), &name, PROFILE).await;
        let error = reply.message["error"].as_str().unwrap_or_default();
        if !allowed {
            assert_eq!(reply.status, 422, "{name:?}: {reply:?}");
            assert!(error.contains("lowercase"), "{name:?}: {reply:?}");
        } else if added.contains(&name) {
            assert_eq!(reply.status, 422, "{name:?}: {reply:?}");
            assert!(error.contains("already"), "{name:?}: {reply:?}");
        } else {
            assert_eq!(reply.status, 201, "{name:?}: {reply:?}");
            added.push(name);
        }
    }
    assert!(added.len() > 20, "{added:?}");
    let [(_, mut shown)] = <[_; 1]>::try_from(login_names_by_profile(&me).await).unwrap();
    shown.sort();
    added.sort();
    assert_eq!(shown, added);
}

#[tokio::test]
async fn a_profile_needs_a_name_of_its_own() {
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    let make = async |name: &str| {
        let body = json!({ "name": name, "logins": [] });
        me.api("POST", "/api/profiles", &body).await
    };
    let long = "é".repeat(60);
    for (sent, name) in [("  Garden ", "Garden"), (&long, &long)] {
        let made = make(sent).await;
        assert_eq!(made.status, 201, "{made:?}");
        let id = made.message["id"].as_str().unwrap();
        let url = proxy.url().replace(PROFILE, id);
        let expected = json!({ "id": id, "name": name, "url": url, "logins": [], "apps": [] });
        assert_eq!(made.message, expected);
    }
    for (name, expected) in [
        ("", "1 to 60 characters"),
        (" ", "1 to 60 characters"),
        ("a\0", "1 to 60 characters"),
        (&(long.clone() + "a"), "1 to 60 characters"),
        ("Garden", "already"),
    ] {
        let reply = make(name).await;
        assert_eq!(reply.status, 422, "{name:?}: {reply:?}");
        let error = reply.message["error"].as_str().unwrap();
        assert!(error.contains(expected), "{name:?}: {error}");
    }
    assert_eq!(login_names_by_profile(&me).await.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_profiles_can_be_filled_at_once() {
    let server = TestServer::open().await;
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    let mut ids = Vec::new();
    for name in ["Attic", "Garden"] {
        let body = json!({ "name": name, "logins": [] });
        let made = me.api("POST", "/api/profiles", &body).await;
        ids.push(made.message["id"].as_str().unwrap().to_owned());
    }
    let mut random = random();
    let mut expected = vec![
        ("Attic".to_owned(), Vec::new()),
        ("Garden".to_owned(), Vec::new()),
        (PROFILE.to_owned(), Vec::new()),
    ];
    let meant: Vec<_> = (0..20)
        .map(|number| {
            let profile = random.usize(..2);
            let name = format!("server-{number:02}");
            expected[profile].1.push(name.clone());
            (name, &ids[profile])
        })
        .collect();

    let url = server.url();
    let adding = meant
        .iter()
        .map(|(name, profile)| add_server(&me, &url, name, profile));
    for reply in join_all(adding).await {
        assert_eq!(reply.status, 201, "{reply:?}");
    }

    assert_eq!(login_names_by_profile(&me).await, expected);
}

#[tokio::test]
async fn a_dead_server_doesnt_slow_the_page() {
    let never_answers = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", never_answers.local_addr().unwrap());
    let server = TestServer::open().await;
    let logins =
        ["work", "home"].map(|label| json!({ "label": label, "url": url, "key": key_of(label) }));
    let profile = json!({ "id": PROFILE, "logins": ["work", "home"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    let me = proxy.signed_in().await;
    let added = add_server(&me, &server.url(), "notes", PROFILE).await;
    assert_eq!(added.status, 201, "{added:?}");
    drop(server);

    let started = Instant::now();
    let names = ["home", "notes", "work"].map(str::to_owned).to_vec();
    assert_eq!(
        login_names_by_profile(&me).await,
        [(PROFILE.to_owned(), names)]
    );
    assert!(started.elapsed() < Duration::from_secs(1));
}

async fn all_logins(me: &Session) -> Vec<Value> {
    let reply = me.api("GET", "/api/logins", &Value::Null).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    reply.message.as_array().unwrap().clone()
}

async fn id_of(me: &Session, login: &str) -> i64 {
    let logins = all_logins(me).await;
    let login = logins.iter().find(|it| it["name"] == login).unwrap();
    login["id"].as_i64().unwrap()
}

async fn logins_of(me: &Session, profile: &str) -> Value {
    let reply = me.api("GET", "/api/profiles", &Value::Null).await;
    let profiles = reply.message.as_array().unwrap();
    let profile = profiles.iter().find(|it| it["id"] == profile).unwrap();
    profile["logins"].clone()
}

async fn set_logins(me: &Session, profile: &str, logins: &[i64]) -> Reply {
    let path = format!("/api/profiles/{profile}/logins");
    me.api("PUT", &path, &json!({ "logins": logins })).await
}

async fn switch(me: &Session, profile: &str, login: &str, on: &[&str], off: &[&str]) -> Reply {
    let path = format!("/api/profiles/{profile}/logins/{login}/tools");
    me.api("PUT", &path, &json!({ "on": on, "off": off })).await
}

fn assert_gone(reply: &Reply) {
    assert_eq!(reply.status, 422, "{reply:?}");
    let error = reply.message["error"].as_str().unwrap();
    assert!(error.contains("gone"), "{error}");
}

struct TwoLogins {
    me: Session,
    work: i64,
    home: i64,
    _server: TestServer,
    _proxy: Proxy,
}

async fn two_logins_in_no_profile() -> TwoLogins {
    let server = TestServer::start(&["work", "home"]).await;
    let proxy = Proxy::start(&server, &logins(&["work", "home"]), &[]).await;
    let list = Proxy::list_tools(&proxy.url().replace(PROFILE, "another1"), OTHER_APP_KEY).await;
    assert_eq!(list.status, 200, "{list:?}");
    let me = proxy.signed_in().await;
    TwoLogins {
        work: id_of(&me, "work").await,
        home: id_of(&me, "home").await,
        me,
        _server: server,
        _proxy: proxy,
    }
}

#[tokio::test]
async fn every_login_shows_its_tools() {
    let database = empty_database().await;
    let store = open(&database).await;
    let tool = |name: &str, more: Value| -> Tool {
        let mut tool = json!({ "name": name, "inputSchema": {} });
        for (key, value) in more.as_object().unwrap() {
            tool[key] = value.clone();
        }
        serde_json::from_value(tool).unwrap()
    };
    let work = add_login(&store, "work").await;
    add_login(&store, "home").await;
    let gone = tool("gone", json!({ "annotations": { "readOnlyHint": true } }));
    store
        .save_tools(work, 0, &[gone], Speaks::New)
        .await
        .unwrap();
    let says = json!({ "destructiveHint": false });
    let list = [
        tool(
            "send",
            json!({ "description": "Send a message", "annotations": says }),
        ),
        tool("about", json!({ "annotations": { "readOnlyHint": true } })),
        tool("remove", json!({ "title": "Remove" })),
    ];
    store.save_tools(work, 0, &list, Speaks::New).await.unwrap();

    let proxy = Proxy::start_on(database, &json!({ "logins": [], "profiles": [] })).await;
    let logins = all_logins(&proxy.signed_in().await).await;
    let server = "http://example.com";
    let tools = json!([
        { "name": "about", "description": "", "effect": "read" },
        { "name": "remove", "description": "", "effect": "delete" },
        { "name": "send", "description": "Send a message", "effect": "change" },
    ]);
    let [home, work_again] = &logins[..] else {
        panic!("{logins:?}")
    };
    assert_eq!(
        *home,
        json!({ "id": home["id"], "name": "home", "server": server, "kind": "key", "account": null, "own_client": false, "permissions": [], "note": "", "problem": null, "reason": null, "tools": [], "tools_from": null })
    );
    assert_eq!(
        *work_again,
        json!({ "id": work, "name": "work", "server": server, "kind": "key", "account": null, "own_client": false, "permissions": [], "note": "", "problem": null, "reason": null, "tools": tools, "tools_from": work_again["tools_from"] })
    );
    assert!(work_again["tools_from"].is_string(), "{work_again}");
}

#[tokio::test]
async fn a_new_profile_has_the_logins_it_was_made_with() {
    let TwoLogins { me, work, home, .. } = &two_logins_in_no_profile().await;
    let make = async |logins: Value| {
        let body = json!({ "name": "Garden", "logins": logins });
        me.api("POST", "/api/profiles", &body).await
    };
    assert_gone(&make(json!([work, 999])).await);

    let made = make(json!([work, home, work])).await;
    assert_eq!(made.status, 201, "its name isn't free: {made:?}");
    let all_on = |login| json!({ "login": login, "tools_off": [] });
    let expected = json!([all_on(home), all_on(work)]);
    assert_eq!(made.message["logins"], expected);
    let id = made.message["id"].as_str().unwrap();
    assert_eq!(logins_of(me, id).await, expected);
}

#[tokio::test]
async fn a_login_that_stays_in_a_profile_keeps_its_switches() {
    let TwoLogins { me, work, home, .. } = &two_logins_in_no_profile().await;
    let off = |login: &i64, tools: &[&str]| json!({ "login": login, "tools_off": tools });
    let both = set_logins(me, PROFILE, &[*work, *home]).await;
    assert_eq!(both.status, 200, "{both:?}");
    assert_eq!(both.message["id"], PROFILE);
    assert_eq!(
        both.message["logins"],
        json!([off(home, &[]), off(work, &[])])
    );
    for login in [work, home] {
        let login = login.to_string();
        let switched = switch(me, PROFILE, &login, &["send"], &["search"]).await;
        assert_eq!((switched.status.as_u16(), &*switched.text), (204, ""));
    }

    let one = set_logins(me, PROFILE, &[*work]).await;
    assert_eq!(one.message["logins"], json!([off(work, &["search"])]));
    let changed = json!([off(home, &[]), off(work, &["search"])]);
    let again = set_logins(me, PROFILE, &[*home, *work]).await;
    assert_eq!(again.message["logins"], changed, "home starts anew");
    let elsewhere = logins_of(me, "another1").await;
    assert_eq!(elsewhere, json!([off(home, &[]), off(work, &[])]));

    assert_gone(&set_logins(me, PROFILE, &[*work, 999]).await);
    for unknown in ["unknown", "a%00"] {
        assert_gone(&set_logins(me, unknown, &[*work]).await);
    }
    assert_eq!(logins_of(me, PROFILE).await, changed);
    let none = set_logins(me, PROFILE, &[]).await;
    assert_eq!(none.message["logins"], json!([]));
    assert_eq!(logins_of(me, "another1").await, elsewhere);
}

#[tokio::test]
async fn a_profile_says_what_is_off_also_while_the_server_doesnt_list_it() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    let garden = store
        .make_profile("Garden", &[work])
        .await
        .unwrap()
        .unwrap();
    let off_after = async |list: &[&str]| {
        let list = list
            .iter()
            .map(|name| json!({ "name": name, "inputSchema": {} }));
        let list: Vec<Tool> = serde_json::from_value(list.collect()).unwrap();
        store.save_tools(work, 0, &list, Speaks::New).await.unwrap();
        let garden = store.profile(&garden.id).await.unwrap().unwrap();
        garden.logins.into_iter().next().unwrap().tools_off
    };
    assert_eq!(off_after(&["search", "send", "wipe"]).await, [""; 0]);
    let off = ["wipe", "send"].map(Into::into);
    assert!(store.switch(&garden.id, work, &[], &off).await.unwrap());
    assert_eq!(off_after(&["search", "new"]).await, ["send", "wipe"]);
}

#[tokio::test]
async fn a_switch_for_something_that_is_gone_is_refused() {
    let TwoLogins { me, work, home, .. } = &two_logins_in_no_profile().await;
    set_logins(me, PROFILE, &[*work]).await;
    let before = logins_of(me, PROFILE).await;
    let [work, home] = [work, home].map(ToString::to_string);
    for (profile, login, on) in [
        (PROFILE, &*home, "send"),
        (PROFILE, "x", "send"),
        (PROFILE, &work, "never listed"),
        ("unknown", &work, "send"),
        ("a%00", &work, "send"),
    ] {
        assert_gone(&switch(me, profile, login, &[on], &["search"]).await);
    }
    assert_eq!(logins_of(me, PROFILE).await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn many_changes_at_once_dont_block_each_other() {
    let database = empty_database().await;
    let store = open(&database).await;
    let mut ids = Vec::new();
    for label in ["a", "b", "c", "d"] {
        ids.push(add_login(&store, label).await);
    }
    let [one, other] = ["One", "Other"].map(|name| store.make_profile(name, &ids));
    let profiles = [one.await.unwrap().unwrap(), other.await.unwrap().unwrap()];
    let tool: Tool = serde_json::from_value(
        json!({ "name": "search", "inputSchema": {}, "annotations": { "readOnlyHint": true } }),
    )
    .unwrap();
    let mut random = random();
    for _ in 0..30 {
        let orders: Vec<Vec<i64>> = (0..8)
            .map(|_| {
                let mut order = ids.clone();
                random.shuffle(&mut order);
                order.truncate(random.usize(1..=4));
                order
            })
            .collect();
        let changes = orders.iter().enumerate().map(|(number, order)| {
            let profile = &profiles[number % 2].id;
            store.set_logins(profile, order)
        });
        let saves = ids
            .iter()
            .map(|id| store.save_tools(*id, 0, std::slice::from_ref(&tool), Speaks::New));
        let (changed, saved) = tokio::join!(join_all(changes), join_all(saves));
        for changed in changed {
            assert!(changed.unwrap());
        }
        for saved in saved {
            saved.unwrap();
        }
        for (number, profile) in profiles.iter().enumerate() {
            let now = store.profile(&profile.id).await.unwrap().unwrap().logins;
            let mut found: Vec<_> = now.iter().map(|it| it.login).collect();
            found.sort();
            let wanted = orders.iter().skip(number).step_by(2).any(|order| {
                let mut order = order.clone();
                order.sort();
                order == found
            });
            assert!(wanted, "{found:?} mixes several of {orders:?}");
            assert!(now.iter().all(|it| it.tools_off.is_empty()), "{now:?}");
        }
    }

    let profile = &profiles[0].id;
    for _ in 0..50 {
        assert!(store.set_logins(profile, &[]).await.unwrap());
        let changes = [&ids[..1], &ids[1..2]].map(|one| store.set_logins(profile, one));
        for changed in join_all(changes).await {
            assert!(changed.unwrap());
        }
        let now = store.profile(profile).await.unwrap().unwrap().logins;
        assert_eq!(now.len(), 1, "the later change replaces the other: {now:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn logins_that_come_and_go_block_nothing() {
    let database = empty_database().await;
    let store = open(&database).await;
    let stays = add_login(&store, "stays").await;
    let [one, other] = ["One", "Other"].map(|name| store.make_profile(name, &[]));
    let [one, other] = [one.await, other.await].map(|made| made.unwrap().unwrap().id);
    let new = |label: &str, profiles: [&String; 2]| NewLogin {
        profiles: profiles.map(String::clone).into(),
        ..new_login(label)
    };
    let list: Vec<Tool> = Vec::new();
    for _ in 0..30 {
        let goes = store.add_login(&new("goes", [&one, &other])).await;
        let goes = goes.unwrap().unwrap();
        let comes = new("comes", [&other, &one]);
        let both = [goes, stays];
        let (deleted, added, saved, first, second) = tokio::join!(
            store.delete_login(goes),
            store.add_login(&comes),
            store.save_tools(goes, 0, &list, Speaks::New),
            store.set_logins(&one, &both),
            store.set_logins(&other, &both),
        );
        assert!(deleted.unwrap());
        saved.unwrap();
        for changed in [first, second] {
            changed.unwrap();
        }
        assert!(store.saved_login(goes).await.unwrap().is_none());
        assert!(!store.set_logins(&one, &both).await.unwrap());
        assert!(store.delete_login(added.unwrap().unwrap()).await.unwrap());
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Member {
    Yes,
    No,
    Changing,
}

#[tokio::test(flavor = "multi_thread")]
async fn no_call_goes_through_a_login_that_isnt_in_the_profile() {
    const LOGINS: [&str; 4] = ["work", "home", "club", "shop"];
    let server = TestServer::start(&LOGINS).await;
    let proxy = Proxy::start(&server, &logins(&LOGINS), &LOGINS).await;
    assert!(!proxy.tools().await.is_empty());
    let me = proxy.signed_in().await;
    let mut ids = Vec::new();
    for login in LOGINS {
        ids.push(id_of(&me, login).await);
    }
    let elsewhere = set_logins(&me, "another1", &ids).await;
    assert_eq!(elsewhere.status, 200, "{elsewhere:?}");
    let history = Mutex::new(vec![[Member::Yes; LOGINS.len()]]);
    let calling = AtomicBool::new(true);

    let change = async {
        let mut random = random();
        while calling.load(SeqCst) {
            let wanted: Vec<_> = (0..LOGINS.len()).filter(|_| random.bool()).collect();
            let after = std::array::from_fn(|login| match wanted.contains(&login) {
                true => Member::Yes,
                false => Member::No,
            });
            let before = *history.lock().unwrap().last().unwrap();
            let during = std::array::from_fn(|login| match before[login] == after[login] {
                true => before[login],
                false => Member::Changing,
            });
            history.lock().unwrap().push(during);
            let wanted: Vec<_> = wanted.into_iter().map(|login| ids[login]).collect();
            let reply = set_logins(&me, PROFILE, &wanted).await;
            assert_eq!(reply.status, 200, "{reply:?}");
            history.lock().unwrap().push(after);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let call = async {
        let apps = (0..8).map(|app| {
            let (proxy, history) = (&proxy, &history);
            async move {
                let mut outcomes = Vec::new();
                for number in 0..40 {
                    let login = (app + number) % LOGINS.len();
                    let call = Call::new(LOGINS[login], "search", &format!("{app}-{number}"));
                    let start = history.lock().unwrap().len() - 1;
                    let worked = proxy.call(&call).await.worked();
                    let history = history.lock().unwrap();
                    let during: Vec<_> = history[start..].iter().map(|it| it[login]).collect();
                    outcomes.push((call, during, worked));
                }
                outcomes
            }
        });
        let outcomes = join_all(apps).await.concat();
        calling.store(false, SeqCst);
        outcomes
    };
    let (outcomes, ()) = tokio::join!(call, change);

    let record = server.calls().await;
    let arrived: Vec<_> = record
        .iter()
        .map(|seen| seen.text.clone().unwrap())
        .collect();
    let (mut inside, mut outside) = (0, 0);
    for (call, during, worked) in &outcomes {
        assert_eq!(arrived.contains(&call.text), *worked, "{call:?}");
        if during.iter().all(|it| *it == Member::Yes) {
            assert!(worked, "{call:?} was refused, although its login was there");
            inside += 1;
        }
        if during.iter().all(|it| *it == Member::No) {
            assert!(
                !worked,
                "{call:?} went through, although its login wasn't there"
            );
            outside += 1;
        }
    }
    assert!(
        inside > 20 && outside > 20,
        "{inside} inside, {outside} outside"
    );
    let meant: Vec<_> = outcomes
        .into_iter()
        .filter_map(|(call, _, worked)| worked.then_some(call))
        .collect();
    let mistakes = mistakes(&meant, &record);
    assert!(mistakes.is_empty(), "{mistakes:#?}");
}
