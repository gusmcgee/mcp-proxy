//! Making profiles and adding servers to them.

mod common;

use backend::{settings::Settings, store::Store};
use common::*;
use futures_util::future::join_all;
use secrecy::SecretBox;
use serde_json::{Value, json};
use std::{
    net::TcpListener,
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
async fn a_profile_comes_back_with_its_servers() {
    let database = empty_database().await;
    let store = open(&database).await;
    let garden = store.make_profile("Garden").await.unwrap().unwrap();
    let attic = store.make_profile("Attic").await.unwrap().unwrap();
    let ids = [&garden.id, &attic.id];
    for id in ids {
        assert_eq!(id.len(), 22);
        assert!(id.chars().all(|it| it.is_ascii_alphanumeric()), "{id}");
    }
    assert_ne!(garden.id, attic.id);

    let url = "http://machine.example:81/mcp?part=1";
    let shown = "http://machine.example:81";
    for (name, profile) in [("b", &garden), ("a", &garden), ("c", &attic)] {
        let added = store.add_server(&profile.id, name, url).await.unwrap();
        assert!(added.is_some());
    }
    for login in store.logins(&garden.id).await.unwrap() {
        assert!(login.key.is_none() && !login.tools_read);
        assert_eq!(login.url, url);
    }
    // One that `seed` made. It has no name, so it shows its ID.
    let labels = ["a".to_owned()];
    let key = APP_KEY.to_owned().into();
    store.add_profile(PROFILE, &labels, &key).await.unwrap();

    let expected = [
        (attic.id, "Attic", ["c"].as_slice()),
        (garden.id, "Garden", &["a", "b"]),
        (PROFILE.to_owned(), PROFILE, &["a"]),
    ];
    let all = store.profiles().await.unwrap();
    assert_eq!(all.len(), expected.len());
    for (found, (id, name, names)) in all.into_iter().zip(expected) {
        let alone = store.profile(&id).await.unwrap().unwrap();
        for profile in [found, alone] {
            assert_eq!((&*profile.id, &*profile.name), (&*id, name));
            let servers = names
                .iter()
                .map(|name| (name.to_string(), shown.to_owned()));
            assert_eq!(profile.servers, servers.collect::<Vec<_>>());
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
    let garden = store.make_profile("Garden").await.unwrap().unwrap();
    let attic = store.make_profile("Attic").await.unwrap().unwrap();
    assert!(store.make_profile("Garden").await.unwrap().is_none());

    let first = store.add_server(&garden.id, "notes", "http://one.example/mcp");
    assert!(first.await.unwrap().is_some());
    let second = store.add_server(&attic.id, "notes", "http://two.example/mcp");
    assert!(second.await.unwrap().is_none());

    let all = store.profiles().await.unwrap();
    let servers: Vec<_> = all.into_iter().map(|it| (it.name, it.servers)).collect();
    let kept = ("notes".to_owned(), "http://one.example".to_owned());
    assert_eq!(
        servers,
        [("Attic".into(), vec![]), ("Garden".into(), vec![kept])]
    );
}

/// Some servers take their key in the address, and nothing tells which part of it that is.
#[tokio::test]
async fn a_key_in_a_server_url_isnt_stored_or_shown_in_plain_text() {
    let server = TestServer::open().await;
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    let addresses = [
        format!("{}?api_key={}", server.url(), key_of("query")),
        format!("{}/{}", server.url(), key_of("path")),
    ];
    for (address, name) in addresses.iter().zip(["query", "path"]) {
        let added = add_server(&me, address, name, PROFILE).await;
        assert_eq!(added.status, 201, "{added:?}");
        assert_eq!(added.text, "");
        let reply = proxy.call(&Call::new(name, "send", name)).await;
        assert!(reply.worked(), "{reply:?}");
    }

    let shown = me.api("GET", "/api/profiles", &Value::Null).await;
    let origin = server.url().replace("/mcp", "");
    let expected = json!([{ "name": "path", "url": origin }, { "name": "query", "url": origin }]);
    assert_eq!(shown.message[0]["servers"], expected, "{shown:?}");
    let (stored, logs) = (proxy.stored(), proxy.logs());
    for marker in MARKERS {
        for (place, text) in [("page", &shown.text), ("database", &stored), ("log", &logs)] {
            assert!(!text.contains(marker), "{marker} is in the {place}");
        }
    }
}

async fn start_with_profile() -> Proxy {
    let profile = json!({ "id": PROFILE, "logins": [], "key": APP_KEY });
    Proxy::start_with(&json!({ "logins": [], "profiles": [profile] })).await
}

async fn add_server(me: &Session, url: &str, name: &str, profile: &str) -> Reply {
    let body = json!({ "url": url, "name": name, "profile": profile });
    me.api("POST", "/api/servers", &body).await
}

/// Each profile's name and the names of its servers.
async fn servers(me: &Session) -> Vec<(String, Vec<String>)> {
    let reply = me.api("GET", "/api/profiles", &Value::Null).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    let text = |value: &Value| value.as_str().unwrap().to_owned();
    let profiles = reply.message.as_array().unwrap().iter().map(|profile| {
        let servers = profile["servers"].as_array().unwrap().iter();
        (
            text(&profile["name"]),
            servers.map(|server| text(&server["name"])).collect(),
        )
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
    let origin = server.url().replace("/mcp", "");
    let notes = json!({ "name": "notes", "url": origin });
    let profile = json!({ "id": PROFILE, "name": PROFILE, "url": proxy.url(), "servers": [notes], "apps": [] });
    assert_eq!(shown.message, json!([profile]));

    // The app sends its own key with this. The server refuses whoever sends it any.
    let call = Call::new("notes", "send", "hello");
    let reply = proxy.call(&call).await;
    assert!(reply.worked(), "{reply:?}");

    let record = server.record().await;
    assert_eq!(record.last().unwrap().text.as_deref(), Some("hello"));
    for request in &record {
        assert_eq!(request.account.as_deref(), Some("open"), "{record:?}");
    }
    // Its tools were saved when it was added, so nobody had to ask again.
    let lists = record
        .iter()
        .filter(|request| request.method.as_deref() == Some("tools/list"));
    assert_eq!(lists.count(), 1, "{record:?}");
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
    assert_eq!(servers(&me).await, [(PROFILE.to_owned(), vec![])]);
    // Its name is still free.
    let added = add_server(&me, &open.url(), "notes", PROFILE).await;
    assert_eq!(added.status, 201, "{added:?}");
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
            // Most names have only what's allowed.
            let some = if random.u8(0..4) == 0 { 12 } else { 7 };
            let characters = characters.map(|_| choices[random.usize(..some)]);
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
    let [(_, mut shown)] = <[_; 1]>::try_from(servers(&me).await).unwrap();
    shown.sort();
    added.sort();
    assert_eq!(shown, added);
}

#[tokio::test]
async fn a_profile_needs_a_name_of_its_own() {
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    let make = async |name: &str| {
        let body = json!({ "name": name });
        me.api("POST", "/api/profiles", &body).await
    };
    let long = "é".repeat(60);
    for (sent, name) in [("  Garden ", "Garden"), (&long, &long)] {
        let made = make(sent).await;
        assert_eq!(made.status, 201, "{made:?}");
        let id = made.message["id"].as_str().unwrap();
        let url = proxy.url().replace(PROFILE, id);
        let expected = json!({ "id": id, "name": name, "url": url, "servers": [], "apps": [] });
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
    assert_eq!(servers(&me).await.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_profiles_can_be_filled_at_once() {
    let server = TestServer::open().await;
    let proxy = start_with_profile().await;
    let me = proxy.signed_in().await;
    let mut ids = Vec::new();
    for name in ["Attic", "Garden"] {
        let body = json!({ "name": name });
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

    assert_eq!(servers(&me).await, expected);
}

#[tokio::test]
async fn a_dead_server_doesnt_slow_the_page() {
    // It takes connections, but never answers.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/mcp", silent.local_addr().unwrap());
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
    assert_eq!(servers(&me).await, [(PROFILE.to_owned(), names)]);
    assert!(started.elapsed() < Duration::from_secs(1));
}
