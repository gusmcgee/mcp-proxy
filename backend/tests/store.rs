use crate::common;

use backend::{
    callers::Caller,
    settings::Settings,
    store::{Credential, Found, Login, NewLogin, NotAdded, Route, Store},
    upstream::Speaks,
};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Payload},
};
use common::*;
use futures_util::future::join_all;
use rmcp::{
    model::{InitializeRequestParams, Tool},
    transport::streamable_http_server::session::{SessionState, SessionStore},
};
use secrecy::{ExposeSecret, SecretBox};
use serde_json::json;
use std::{
    collections::HashSet,
    fs,
    net::TcpListener,
    path::Path,
    process::Stdio,
    time::{Duration, Instant},
};
use url::Url;

const KEY_FILE: [u8; 32] = [7; 32];

const ANOTHER_KEY_FILE: [u8; 32] = [251; 32];

async fn try_to_open(database_url: String, key_file: [u8; 32]) -> anyhow::Result<Store> {
    let settings = Settings {
        database_url: database_url.into(),
        key: SecretBox::new(Box::new(key_file)),
    };
    Store::open(&settings).await
}

pub(crate) async fn open(database: &Database) -> Store {
    try_to_open(database.url(), KEY_FILE).await.unwrap()
}

async fn fits(database: &Database, key_file: [u8; 32]) -> bool {
    match try_to_open(database.url(), key_file).await {
        Ok(_) => true,
        Err(error) => {
            assert!(error.to_string().contains("doesn't fit"), "{error:?}");
            false
        }
    }
}

fn make_it_as_the_version_before_left_it(database: &Database) {
    database.sql(
        "drop table key_check;
         delete from _sqlx_migrations where description = 'key check'",
    );
}

pub(crate) fn new_login(label: &str) -> NewLogin {
    NewLogin {
        label: label.into(),
        url: "http://example.com/mcp".parse().unwrap(),
        note: String::new(),
        credential: Credential::Key {
            header: None,
            key: key_of(label).into(),
        },
        profiles: Vec::new(),
    }
}

pub(crate) async fn add_login(store: &Store, label: &str) -> i64 {
    store.add_login(&new_login(label)).await.unwrap().unwrap()
}

fn key(login: &Login) -> String {
    match &login.credential {
        Credential::Key { header: None, key } => key.expose_secret().into(),
        _ => panic!("the login {:?} has no usual key", login.label),
    }
}

pub(crate) async fn add_profile(store: &Store, id: &str, labels: &[&str]) {
    let labels: Vec<_> = labels.iter().map(ToString::to_string).collect();
    store
        .add_profile(id, &labels, &app_key(id).into())
        .await
        .unwrap();
}

fn app_key(profile: &str) -> String {
    key_of(&format!("app-{profile}"))
}

#[derive(Debug, PartialEq)]
struct Target {
    label: String,
    key: String,
    name_on_server: String,
}

pub(crate) async fn is_known(store: &Store, profile: &str, name: &str) -> bool {
    !matches!(store.find(profile, name).await.unwrap(), Found::Unknown)
}

async fn route(store: &Store, profile: &str, name: &str) -> Option<Route> {
    match store.find(profile, name).await.unwrap() {
        Found::Route(route) => Some(*route),
        Found::Off { .. } => panic!("{name} is off"),
        Found::Unknown => None,
    }
}

async fn find(store: &Store, profile: &str, name: &str) -> Option<Target> {
    let Route {
        login,
        name_on_server,
        ..
    } = route(store, profile, name).await?;
    Some(Target {
        key: key(&login),
        label: login.label,
        name_on_server,
    })
}

fn tool(name: &str, wants_headers: bool) -> Tool {
    let part = if wants_headers {
        json!({ "type": "string", "x-mcp-header": "Part" })
    } else {
        json!({ "type": "string" })
    };
    let schema = json!({ "type": "object", "anyOf": [{ "properties": { "part": part } }] });
    let says = json!({ "readOnlyHint": true });
    let tool = json!({ "name": name, "inputSchema": schema, "annotations": says });
    serde_json::from_value(tool).unwrap()
}

fn plain(names: &[&str]) -> Vec<Tool> {
    names.iter().map(|name| tool(name, false)).collect()
}

fn found(label: &str, tool: &str) -> Option<Target> {
    Some(Target {
        label: label.into(),
        key: key_of(label),
        name_on_server: tool.into(),
    })
}

#[derive(Debug, PartialEq)]
struct SavedLogin {
    id: i64,
    label: String,
    key: String,
    tools_read: bool,
}

async fn logins(store: &Store, profile: &str) -> Vec<SavedLogin> {
    let logins = store.logins(profile).await.unwrap();
    logins
        .into_iter()
        .map(|login| {
            assert_eq!(login.url.as_str(), "http://example.com/mcp");
            SavedLogin {
                id: login.id,
                key: key(&login),
                label: login.label,
                tools_read: login.tools_read,
            }
        })
        .collect()
}

#[tokio::test]
async fn a_login_comes_back_with_its_key() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    let home = add_login(&store, "home").await;
    add_login(&store, "other").await;
    add_profile(&store, "a", &["work", "home"]).await;
    add_profile(&store, "b", &["other"]).await;

    let login = |id, label: &str, tools_read| SavedLogin {
        id,
        label: label.to_owned(),
        key: key_of(label),
        tools_read,
    };
    assert_eq!(
        logins(&store, "a").await,
        [login(home, "home", false), login(work, "work", false)]
    );

    store
        .save_tools(work, 0, &plain(&["send"]), Speaks::New)
        .await
        .unwrap();
    assert_eq!(
        logins(&store, "a").await,
        [login(home, "home", false), login(work, "work", true)]
    );

    let stored = database.stored();
    assert!(stored.contains("other"), "{stored}");
    for marker in MARKERS {
        assert!(!stored.contains(marker), "a key is readable in {stored}");
    }
}

#[tokio::test]
async fn a_tool_is_only_found_in_its_own_profile() {
    let database = empty_database().await;
    let store = open(&database).await;
    let mut random = random();
    let mut labels = HashSet::new();
    let mut names = HashSet::new();
    let profile_of_each_login = [0, 0, 1];

    for round in 0..20 {
        let profiles = [format!("a{round}"), format!("b{round}")];
        let mut members = [Vec::new(), Vec::new()];
        let mut tools = Vec::new();
        for profile in profile_of_each_login {
            let label = loop {
                let letters = 0..random.usize(1..=16);
                let label: String = letters
                    .map(|_| random.choice(['a', 'b', '7', '_', '-']).unwrap())
                    .collect();
                if !label.contains("__") && labels.insert(label.clone()) {
                    break label;
                }
            };
            let mut own = HashSet::new();
            while own.len() < 8 {
                let parts = 0..random.usize(1..=5);
                let tool: String = parts
                    .map(|_| random.choice(["a", "_", "__", "-", "."]).unwrap())
                    .collect();
                if names.insert(format!("{label}__{tool}")) {
                    own.insert(tool);
                }
            }
            let id = add_login(&store, &label).await;
            let own: Vec<_> = own.into_iter().collect();
            let tools_of_login: Vec<_> = own.iter().map(String::as_str).collect();
            store
                .save_tools(id, 0, &plain(&tools_of_login), Speaks::New)
                .await
                .unwrap();
            tools.extend(own.into_iter().map(|tool| (profile, label.clone(), tool)));
            members[profile].push(label);
        }
        for (profile, members) in profiles.iter().zip(&members) {
            let members: Vec<_> = members.iter().map(String::as_str).collect();
            add_profile(&store, profile, &members).await;
        }

        for (profile, label, tool) in tools {
            let name = format!("{label}__{tool}");
            let own = find(&store, &profiles[profile], &name).await;
            assert_eq!(own, found(&label, &tool), "{name}");
            for elsewhere in [&*profiles[1 - profile], "unknown"] {
                assert_eq!(find(&store, elsewhere, &name).await, None, "{name}");
            }
        }
    }
}

async fn names_and_servers(store: &Store) -> Vec<(String, String)> {
    let logins = store.shown_logins(None).await.unwrap().into_iter();
    logins.map(|login| (login.name, login.server)).collect()
}

fn shown(name: &str, server: &str) -> (String, String) {
    (name.to_owned(), server.to_owned())
}

#[tokio::test]
async fn only_the_start_of_a_server_url_is_readable() {
    let database = empty_database().await;
    let store = open(&database).await;
    add_profile(&store, "a", &[]).await;
    let [user, password, path, query, part] =
        ["user", "password", "path", "query", "part"].map(key_of);
    let start = "http://example.com:81";
    let url = format!("http://{user}:{password}@example.com:81/{path}?key={query}#{part}");
    let url: Url = url.parse().unwrap();
    let login = NewLogin {
        url: url.clone(),
        profiles: vec!["a".into()],
        ..new_login("notes")
    };
    store.add_login(&login).await.unwrap().unwrap();

    assert_eq!(store.logins("a").await.unwrap()[0].url, url);
    assert_eq!(names_and_servers(&store).await, [shown("notes", start)]);
    let stored = database.stored();
    assert!(stored.contains(start), "{stored}");
    for marker in MARKERS {
        assert!(!stored.contains(marker), "a key is readable in {stored}");
    }
}

#[tokio::test]
async fn a_name_that_two_logins_share_is_not_found() {
    let database = empty_database().await;
    let store = open(&database).await;
    for (label, tool) in [("a_", "x"), ("a", "_x")] {
        let id = add_login(&store, label).await;
        store
            .save_tools(id, 0, &plain(&[tool]), Speaks::New)
            .await
            .unwrap();
    }
    add_profile(&store, "both", &["a_", "a"]).await;
    add_profile(&store, "first", &["a_"]).await;
    add_profile(&store, "second", &["a"]).await;

    assert_eq!(find(&store, "both", "a___x").await, None);
    assert_eq!(find(&store, "first", "a___x").await, found("a_", "x"));
    assert_eq!(find(&store, "second", "a___x").await, found("a", "_x"));
}

#[tokio::test]
async fn tools_read_with_an_old_key_are_not_saved() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let login = store.saved_login(work).await.unwrap().unwrap();
    let new_note = store
        .change_login(&login, Some("Mine"), None, None, None)
        .await;
    assert_eq!(new_note.unwrap(), Some(0));
    let key = key_of("new").into();
    let new_key = store
        .change_login(&login, None, None, Some(&key), None)
        .await;
    assert_eq!(new_key.unwrap(), Some(1));

    store
        .save_tools(work, 1, &plain(&["new"]), Speaks::New)
        .await
        .unwrap();
    store
        .save_tools(work, 0, &plain(&["old"]), Speaks::New)
        .await
        .unwrap();

    assert_eq!(find(&store, "a", "work__old").await, None);
    assert!(is_known(&store, "a", "work__new").await);
}

#[tokio::test]
async fn saving_tools_replaces_the_old_ones() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    let home = add_login(&store, "home").await;
    add_profile(&store, "a", &["work", "home"]).await;
    store
        .save_tools(home, 0, &plain(&["x"]), Speaks::New)
        .await
        .unwrap();

    store
        .save_tools(work, 0, &plain(&["x", "y"]), Speaks::New)
        .await
        .unwrap();
    let with_one_named_twice = plain(&["y", "z", "z"]);
    store
        .save_tools(work, 0, &with_one_named_twice, Speaks::New)
        .await
        .unwrap();

    assert_eq!(find(&store, "a", "work__x").await, None);
    assert_eq!(find(&store, "a", "work__y").await, found("work", "y"));
    assert!(is_known(&store, "a", "work__z").await);
    assert_eq!(find(&store, "a", "home__x").await, found("home", "x"));
}

#[tokio::test]
async fn a_list_of_a_login_deleted_meanwhile_is_dropped() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    store
        .save_tools(work, 0, &plain(&["x"]), Speaks::New)
        .await
        .unwrap();
    assert!(store.delete_login(work).await.unwrap());

    store
        .save_tools(work, 0, &plain(&["late"]), Speaks::New)
        .await
        .unwrap();
    let stored = database.stored();
    assert!(!stored.contains("late"), "{stored}");
    assert!(!is_known(&store, "a", "work__x").await);
}

#[tokio::test]
async fn two_lists_saved_at_once_never_mix() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let lists = [["a1", "a2"], ["b1", "b2"]].map(|names| plain(&names));

    for _ in 0..20 {
        store
            .save_tools(work, 0, &plain(&["old"]), Speaks::New)
            .await
            .unwrap();
        let saves = lists
            .each_ref()
            .map(|list| store.save_tools(work, 0, list, Speaks::New));
        for saved in join_all(saves).await {
            saved.unwrap();
        }
        let mut kept = Vec::new();
        for name in ["a1", "a2", "b1", "b2"] {
            if is_known(&store, "a", &format!("work__{name}")).await {
                kept.push(name);
            }
        }
        assert!(
            [["a1", "a2"], ["b1", "b2"]].contains(&kept[..].try_into().unwrap()),
            "{kept:?}"
        );
    }
}

#[tokio::test]
async fn it_knows_which_tools_want_headers() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let wants = async |tool: &str| {
        let found = route(&store, "a", &format!("work__{tool}")).await;
        found.unwrap().wants_headers
    };

    for (x, y) in [(false, true), (true, false)] {
        let tools = [("x", x), ("y", y), ("twice", x), ("twice", y)];
        let tools = tools.map(|(name, wants)| tool(name, wants));
        store
            .save_tools(work, 0, &tools, Speaks::New)
            .await
            .unwrap();
        let saved = [wants("x").await, wants("y").await];
        assert_eq!(saved, [x, y], "the names stay, and only this changes");
        assert!(wants("twice").await, "one of the two wants them");
    }
}

#[tokio::test]
async fn a_key_moved_to_another_login_is_refused() {
    let database = empty_database().await;
    let store = open(&database).await;
    add_login(&store, "work").await;
    add_login(&store, "home").await;
    add_profile(&store, "a", &["work", "home"]).await;
    assert_eq!(logins(&store, "a").await.len(), 2);

    database.sql(
        "update logins set key_encrypted = (select key_encrypted from logins where label = 'work')
         where label = 'home'",
    );

    let error = store.logins("a").await.err().unwrap();
    let error = format!("{error:?}");
    assert!(error.contains("home"), "{error}");
    for key in [key_of("work"), key_of("home")] {
        assert!(!error.contains(&key), "{error}");
    }
}

#[tokio::test]
async fn the_error_about_a_damaged_key_doesnt_hold_it() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let not_text = [&[0xff], key_of("work").as_bytes()].concat();
    let nonce = [1; 24];
    let encrypted = XChaCha20Poly1305::new(&KEY_FILE.into())
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &not_text,
                aad: &work.to_be_bytes(),
            },
        )
        .unwrap();
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|it| format!("{it:02x}")).collect() };
    database.sql(&format!(
        "update logins set key_encrypted = '\\x{}{}'",
        hex(&nonce),
        hex(&encrypted)
    ));

    let error = store.logins("a").await.err().unwrap();
    assert!(format!("{error:?}").contains("it isn't text"), "{error:?}");
    let bytes_of_the_key = format!("{:?}", key_of("work").as_bytes());
    let bytes_of_the_key = bytes_of_the_key.trim_matches(['[', ']']);
    for cause in error.chain() {
        let shown = format!("{cause} {cause:?}");
        assert!(!shown.contains(&key_of("work")), "{shown}");
        assert!(!shown.contains(bytes_of_the_key), "{shown}");
    }
}

#[tokio::test]
async fn a_login_whose_address_was_saved_readable_still_works() {
    let database = empty_database().await;
    let store = open(&database).await;
    add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    database.sql("update logins set url = 'http://example.com/mcp', url_encrypted = null");

    assert_eq!(logins(&store, "a").await[0].key, key_of("work"));
    let expected = [shown("work", "http://example.com")];
    assert_eq!(names_and_servers(&store).await, expected);
}

#[tokio::test]
async fn an_older_version_starts_on_a_newer_database() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    drop(store);
    database.sql(
        "insert into _sqlx_migrations (version, description, success, checksum, execution_time)
         values (20990101000000, 'from a newer version', true, 'x', 1)",
    );

    let store = open(&database).await;

    let login = SavedLogin {
        id: work,
        label: "work".to_owned(),
        key: key_of("work"),
        tools_read: false,
    };
    assert_eq!(logins(&store, "a").await, [login]);
}

#[tokio::test]
async fn tools_that_the_version_before_saved_may_want_headers_until_they_are_listed_again() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    store
        .save_tools(work, 0, &plain(&["x"]), Speaks::New)
        .await
        .unwrap();
    let wants = async || {
        let found = route(&store, "a", "work__x").await;
        found.unwrap().wants_headers
    };

    let save_as_the_version_before = || {
        database.sql("delete from tools");
        database.sql("insert into tools (login_id, name) select id, 'x' from logins");
    };
    save_as_the_version_before();
    assert!(wants().await);

    store
        .save_tools(work, 0, &plain(&["x"]), Speaks::New)
        .await
        .unwrap();
    assert!(!wants().await);
}

#[tokio::test]
async fn only_a_profiles_own_key_opens_it() {
    let database = empty_database().await;
    let store = open(&database).await;
    for id in ["a", "b"] {
        add_profile(&store, id, &[]).await;
    }

    for (profile, key, expected) in [
        ("a", app_key("a"), true),
        ("b", app_key("b"), true),
        ("a", app_key("b"), false),
        ("b", app_key("a"), false),
        ("a", String::new(), false),
        ("unknown", app_key("a"), false),
        ("", app_key("a"), false),
    ] {
        let opens = store.opens(profile, &key).await.unwrap();
        assert_eq!(opens, expected, "{profile} with {key}");
    }
}

#[tokio::test]
async fn bad_labels_are_refused() {
    let database = empty_database().await;
    let store = open(&database).await;

    let taken = "work";
    for label in ["a", "_a_", "a_b-c1", "abcdefghijklmnop", taken] {
        let added = store.add_login(&new_login(label)).await;
        assert!(matches!(added, Ok(Ok(_))), "{label:?}: {added:?}");
    }
    let bad = ["", "Work", "a__b", "a b", "é", "b\n", "abcdefghijklmnopq"];
    for label in bad {
        let added = store.add_login(&new_login(label)).await;
        assert!(added.is_err(), "{label:?}");
    }
    let again = store.add_login(&new_login(taken)).await.unwrap();
    assert_eq!(again, Err(NotAdded::NameTaken));
}

#[tokio::test]
async fn a_profile_with_an_unknown_login_is_refused() {
    let database = empty_database().await;
    let store = open(&database).await;
    add_login(&store, "work").await;

    let labels = ["work".to_owned(), "nobody".to_owned()];
    let added = store.add_profile("a", &labels, &app_key("a").into()).await;

    let error = format!("{:?}", added.unwrap_err());
    assert!(error.contains("nobody"), "{error}");
    assert!(!store.opens("a", &app_key("a")).await.unwrap());
    add_profile(&store, "a", &["work"]).await;
    assert!(store.opens("a", &app_key("a")).await.unwrap());
}

#[tokio::test]
async fn a_wrong_key_file_is_explained() {
    let database = empty_database().await;
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("a-wrong-key-file");
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let error = || {
        let done = program("seed", &database, &folder)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!done.status.success());
        String::from_utf8(done.stderr).unwrap()
    };

    let missing = error();
    fs::write(folder.join("key"), [7; 31]).unwrap();
    let short = error();
    fs::remove_dir_all(&folder).unwrap();

    let path = folder.join("key").display().to_string();
    assert!(missing.contains(&path), "{missing}");
    assert!(short.contains("KEY_FILE"), "{short}");
    assert!(short.contains("32 bytes"), "{short}");
}

#[tokio::test]
async fn the_backend_doesnt_start_with_a_key_that_doesnt_fit() {
    let database = empty_database().await;
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("a-key-that-doesnt-fit");
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let address_that_ends_every_start = taken.local_addr().unwrap().to_string();
    let start_with = |key_file: [u8; 32]| {
        fs::write(folder.join("key"), key_file).unwrap();
        let done = program("backend", &database, &folder)
            .env("LISTEN", &address_that_ends_every_start)
            .env("LISTEN_DASHBOARD", "127.0.0.1:0")
            .env("PUBLIC_ADDRESS", "http://localhost:8000")
            .env("DASHBOARD_PORT", "8001")
            .output()
            .unwrap();
        assert!(!done.status.success());
        String::from_utf8([done.stdout, done.stderr].concat()).unwrap()
    };
    let only_the_address_is_wrong = format!("{address_that_ends_every_start} can't be used");

    let first = start_with(KEY_FILE);
    let swapped = start_with(ANOTHER_KEY_FILE);
    let put_back = start_with(KEY_FILE);
    fs::remove_dir_all(&folder).unwrap();

    assert!(first.contains(&only_the_address_is_wrong), "{first}");
    assert!(
        swapped.contains("KEY_FILE doesn't fit this database"),
        "{swapped}"
    );
    assert!(swapped.contains("Put the key back"), "{swapped}");
    assert!(!swapped.contains("251"), "{swapped}");
    assert!(!swapped.contains("fbfb"), "{swapped}");
    assert!(put_back.contains(&only_the_address_is_wrong), "{put_back}");
}

#[tokio::test]
async fn a_database_from_the_version_before_keeps_the_key_that_opens_its_logins() {
    let database = empty_database().await;
    let store = open(&database).await;
    add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    make_it_as_the_version_before_left_it(&database);

    assert!(!fits(&database, ANOTHER_KEY_FILE).await);
    assert!(fits(&database, KEY_FILE).await);
    database.sql("delete from logins");
    assert!(!fits(&database, ANOTHER_KEY_FILE).await);
    assert!(fits(&database, KEY_FILE).await);
}

#[tokio::test]
async fn one_login_that_cant_be_opened_doesnt_stop_an_older_database() {
    let database = empty_database().await;
    let store = open(&database).await;
    for label in ["damaged", "work", "damaged-too"] {
        add_login(&store, label).await;
    }
    add_profile(&store, "a", &["work"]).await;
    database.sql("update logins set key_encrypted = 'x' where label like 'damaged%'");
    make_it_as_the_version_before_left_it(&database);

    assert!(!fits(&database, ANOTHER_KEY_FILE).await);
    let store = open(&database).await;
    assert_eq!(logins(&store, "a").await[0].key, key_of("work"));
}

#[tokio::test]
async fn of_several_keys_at_once_only_one_gets_an_empty_database() {
    let database = empty_database().await;
    open(&database).await;
    for _ in 0..10 {
        database.sql("delete from key_check");
        let starts = (0..8).map(|key| fits(&database, [key; 32]));
        let fitting = join_all(starts).await.into_iter().filter(|fits| *fits);
        assert_eq!(fitting.count(), 1);
    }
}

#[tokio::test]
async fn odd_text_from_outside_breaks_nothing() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;

    let with_a_zero = "x\0";
    let too_long_for_an_index = "x".repeat(10_000);
    let odd = [with_a_zero, &too_long_for_an_index];
    let names = plain(&[odd[0], odd[1], "y"]);
    store
        .save_tools(work, 0, &names, Speaks::New)
        .await
        .unwrap();

    assert_eq!(find(&store, "a", "work__y").await, found("work", "y"));
    for name in odd {
        assert!(!Store::can_hold(name));
        assert_eq!(find(&store, "a", &format!("work__{name}")).await, None);
    }
    assert!(Store::can_hold("y"));
    assert!(!store.opens("a\0", &app_key("a")).await.unwrap());
}

#[tokio::test]
async fn an_app_hears_soon_that_the_database_is_down() {
    let nobody_listens = "postgres://postgres:postgres@127.0.0.1:1/postgres";
    let started = Instant::now();
    let error = try_to_open(nobody_listens.to_owned(), KEY_FILE)
        .await
        .err()
        .unwrap();
    assert!(error.to_string().contains("can't be reached"), "{error:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[tokio::test]
async fn an_app_session_is_nobodys_until_it_is_given_to_one_app() {
    let database = empty_database().await;
    let store = open(&database).await;
    let state = SessionState::new(InitializeRequestParams::default());
    store.store("session", &state).await.unwrap();
    let [owner, other] = ["owner", "other"].map(|name| Caller(name.to_owned()));
    let may_use = async |caller| store.use_app_session("session", caller).await.unwrap();
    let give = async |caller| store.give_app_session("session", caller).await.unwrap();

    assert!(!may_use(&owner).await);
    assert!(give(&owner).await);
    assert!(may_use(&owner).await);

    assert!(!give(&other).await);
    assert!(!may_use(&other).await);
    assert!(may_use(&owner).await);
}

async fn proxy_with_an_app(database: Database) -> (Proxy, Session, SmallApp, Tokens) {
    let profile = json!({ "id": PROFILE, "logins": [], "key": APP_KEY });
    let proxy = Proxy::start_on(database, &json!({ "logins": [], "profiles": [profile] })).await;
    let me = proxy.signed_in().await;
    let (app, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &proxy.url()).await;
    (proxy, me, app, tokens)
}

#[tokio::test]
async fn a_first_use_and_a_repeated_renewal_at_once_dont_deadlock() {
    let (proxy, _, app, first) = proxy_with_an_app(postgres_of_its_own().await).await;
    let renewed = Tokens::from(&app.renew(&proxy, &first).await);
    proxy.sql(
        "create function wait_for_the_renewal() returns trigger language plpgsql as $$ begin
           for tenth in 1..100 loop
             exit when exists (select from pg_locks where not granted);
             perform pg_sleep(0.1);
           end loop;
           return null;
         end $$;
         create trigger wait_for_the_renewal after update on app_tokens for each row
           when (old.first_used_at is null and new.first_used_at is not null)
           execute function wait_for_the_renewal()",
    );
    let renew_during_the_use = async {
        let used = "exists (select from pg_stat_activity where wait_event = 'PgSleep')";
        wait_for("The first use", async || proxy.holds(used).then_some(())).await;
        app.renew(&proxy, &first).await
    };
    let url = proxy.url();
    let (used, again) = tokio::join!(
        Proxy::list_tools(&url, &renewed.access),
        renew_during_the_use
    );
    assert_eq!(used.status, 200, "{used:?}");
    assert_eq!(Tokens::from(&again).access, renewed.access);
}

#[tokio::test]
async fn the_last_use_of_an_app_is_written_down_once_a_minute() {
    let (proxy, me, _, tokens) = proxy_with_an_app(empty_database().await).await;
    let last_use_after_a_call = async || {
        let reply = Proxy::list_tools(&proxy.url(), &tokens.access).await;
        assert_eq!(reply.status, 200, "{reply:?}");
        me.apps(PROFILE).await[0]["last_used_at"].clone()
    };
    let first = last_use_after_a_call().await;
    assert!(first.is_string(), "{first}");
    proxy.wait(30);
    assert_eq!(last_use_after_a_call().await, first);
    proxy.wait(31);
    assert_ne!(last_use_after_a_call().await, first);
}

#[tokio::test]
async fn a_database_from_before_sign_ins_keeps_its_logins() {
    let database = empty_database().await;
    let store = open(&database).await;
    add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    drop(store);
    database.sql(
        "alter table logins drop sign_in_encrypted, drop sign_in_version;
         delete from _sqlx_migrations where description = 'sign ins'",
    );

    let store = open(&database).await;
    let after = logins(&store, "a").await;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].key, key_of("work"));
    assert!(store.sign_in(after[0].id).await.unwrap().is_none());
}
