//! Logins, profiles and tools in a real Postgres. Every query in `store.rs` runs here.

mod common;

use backend::{
    settings::Settings,
    store::{Route, SavedTool, Store},
};
use common::*;
use futures_util::future::join_all;
use secrecy::{ExposeSecret, SecretBox, SecretString};
use sqlx::PgPool;
use std::{collections::HashSet, fs, path::Path, process::Stdio};

async fn open(database: &Database) -> Store {
    let settings = Settings {
        database_url: database.url().into(),
        key: SecretBox::new(Box::new([7; 32])),
    };
    Store::open(&settings).await.unwrap()
}

/// Adds a login that holds the made-up key of the account with the same name as its label.
async fn add_login(store: &Store, label: &str) -> i64 {
    store
        .add_login(label, "http://example.com/mcp", &key_of(label).into())
        .await
        .unwrap()
}

async fn add_profile(store: &Store, id: &str, labels: &[&str]) {
    let labels: Vec<_> = labels.iter().map(ToString::to_string).collect();
    store
        .add_profile(id, &labels, &app_key(id).into())
        .await
        .unwrap();
}

fn app_key(profile: &str) -> String {
    key_of(&format!("app-{profile}"))
}

/// The label and key of the login that a call goes to, and the name it calls there.
async fn find(store: &Store, profile: &str, name: &str) -> Option<[String; 3]> {
    let Route {
        login,
        name_on_server,
        ..
    } = store.find(profile, name).await.unwrap()?;
    let key = login.key.unwrap().expose_secret().into();
    Some([login.label, key, name_on_server])
}

fn tool(name: &str, wants_headers: bool) -> SavedTool {
    let name = name.to_owned();
    SavedTool {
        name,
        wants_headers,
    }
}

fn plain(names: &[&str]) -> Vec<SavedTool> {
    names.iter().map(|name| tool(name, false)).collect()
}

fn found(label: &str, tool: &str) -> Option<[String; 3]> {
    Some([label.into(), key_of(label), tool.into()])
}

/// Each login of the profile, with its key and whether its tools have been read.
async fn logins(store: &Store, profile: &str) -> Vec<(i64, String, String, bool)> {
    let logins = store.logins(profile).await.unwrap();
    logins
        .into_iter()
        .map(|login| {
            assert_eq!(login.url, "http://example.com/mcp");
            let key = login.key.unwrap().expose_secret().to_owned();
            (login.id, login.label, key, login.tools_read)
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

    let login = |id, label: &str, read| (id, label.to_owned(), key_of(label), read);
    assert_eq!(
        logins(&store, "a").await,
        [login(home, "home", false), login(work, "work", false)]
    );

    store.replace_tools(work, &plain(&["send"])).await.unwrap();
    assert_eq!(
        logins(&store, "a").await,
        [login(home, "home", false), login(work, "work", true)]
    );

    // The database knows the logins and the profiles, but none of their keys.
    let stored = database.stored();
    assert!(stored.contains("other"), "{stored}");
    for marker in MARKERS {
        assert!(!stored.contains(marker), "{stored}");
    }
}

#[tokio::test]
async fn a_tool_is_only_found_in_its_own_profile() {
    let database = empty_database().await;
    let store = open(&database).await;
    let mut random = random();
    let mut labels = HashSet::new();
    let mut names = HashSet::new();

    for round in 0..20 {
        let profiles = [format!("a{round}"), format!("b{round}")];
        // Two logins go in the first profile and one in the second.
        let mut members = [Vec::new(), Vec::new()];
        let mut tools = Vec::new();
        for profile in [0, 0, 1] {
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
                .replace_tools(id, &plain(&tools_of_login))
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

#[tokio::test]
async fn a_name_that_two_logins_share_is_not_found() {
    let database = empty_database().await;
    let store = open(&database).await;
    for (label, tool) in [("a_", "x"), ("a", "_x")] {
        let id = add_login(&store, label).await;
        store.replace_tools(id, &plain(&[tool])).await.unwrap();
    }
    add_profile(&store, "both", &["a_", "a"]).await;
    add_profile(&store, "first", &["a_"]).await;
    add_profile(&store, "second", &["a"]).await;

    assert_eq!(find(&store, "both", "a___x").await, None);
    assert_eq!(find(&store, "first", "a___x").await, found("a_", "x"));
    assert_eq!(find(&store, "second", "a___x").await, found("a", "_x"));
}

#[tokio::test]
async fn saving_tools_replaces_the_old_ones() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    let home = add_login(&store, "home").await;
    add_profile(&store, "a", &["work", "home"]).await;
    store.replace_tools(home, &plain(&["x"])).await.unwrap();

    store
        .replace_tools(work, &plain(&["x", "y"]))
        .await
        .unwrap();
    // A server may name a tool twice.
    store
        .replace_tools(work, &plain(&["y", "z", "z"]))
        .await
        .unwrap();

    assert_eq!(find(&store, "a", "work__x").await, None);
    assert_eq!(find(&store, "a", "work__y").await, found("work", "y"));
    assert_eq!(find(&store, "a", "work__z").await, found("work", "z"));
    assert_eq!(find(&store, "a", "home__x").await, found("home", "x"));
}

#[tokio::test]
async fn two_lists_saved_at_once_never_mix() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let lists = [["a1", "a2"], ["b1", "b2"]].map(|names| plain(&names));

    for _ in 0..20 {
        store.replace_tools(work, &plain(&["old"])).await.unwrap();
        let saves = lists.each_ref().map(|list| store.replace_tools(work, list));
        for saved in join_all(saves).await {
            saved.unwrap();
        }
        let mut kept = Vec::new();
        for name in ["a1", "a2", "b1", "b2"] {
            let tool = find(&store, "a", &format!("work__{name}")).await;
            kept.extend(tool.map(|_| name));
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
        let found = store.find("a", &format!("work__{tool}")).await.unwrap();
        found.unwrap().wants_headers
    };

    // The second time, only that changes. A server may name a tool twice, and either may want them.
    for (x, y) in [(false, true), (true, false)] {
        let tools = [("x", x), ("y", y), ("z", x), ("z", y)];
        let tools = tools.map(|(name, wants)| tool(name, wants));
        store.replace_tools(work, &tools).await.unwrap();
        assert_eq!([wants("x").await, wants("y").await], [x, y]);
        assert!(wants("z").await);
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

/// An update can be undone. The version before then reads what this one wrote, with this query.
#[tokio::test]
async fn the_version_before_can_still_use_its_logins() {
    let database = empty_database().await;
    let store = open(&database).await;
    add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let added = store.add_server("a", "notes", "http://example.com/mcp?part=1");
    assert!(added.await.unwrap().is_some());
    let store = open(&database).await;

    let pool = PgPool::connect(&database.url()).await.unwrap();
    let logins: Vec<(String, String, Vec<u8>)> =
        sqlx::query_as("select label, url, key_encrypted from logins order by label")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(logins[0].0, "notes");
    assert_eq!(logins[1].0, "work");
    assert_eq!(logins[1].1, "http://example.com/mcp");

    let shown = store.profile("a").await.unwrap().unwrap().servers;
    let origin = |name: &str| (name.to_owned(), "http://example.com".to_owned());
    assert_eq!(shown, [origin("notes"), origin("work")]);
}

/// The version before saves no more than names. Its tools may want headers until they're listed again.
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

    let login = (work, "work".to_owned(), key_of("work"), false);
    assert_eq!(logins(&store, "a").await, [login]);
}

#[tokio::test]
async fn it_can_use_the_tools_that_the_version_before_saved() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    store.replace_tools(work, &plain(&["x"])).await.unwrap();
    let wants = async || {
        store
            .find("a", "work__x")
            .await
            .unwrap()
            .unwrap()
            .wants_headers
    };

    // This is how it saves them.
    database.sql("delete from tools");
    database.sql("insert into tools (login_id, name) select id, 'x' from logins");
    assert!(wants().await);

    store.replace_tools(work, &plain(&["x"])).await.unwrap();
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
    let key = SecretString::from(key_of("work"));
    let url = "http://example.com/mcp";

    for label in ["a", "_a_", "a_b-c1", "abcdefghijklmnop", "work"] {
        let added = store.add_login(label, url, &key).await;
        assert!(added.is_ok(), "{label:?}: {added:?}");
    }
    let bad = [
        "",
        "Work",
        "a__b",
        "a b",
        "é",
        "b\n",
        "abcdefghijklmnopq",
        "work", // It's taken.
    ];
    for label in bad {
        let added = store.add_login(label, url, &key).await;
        assert!(added.is_err(), "{label:?}");
    }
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
    // Nothing is left of it, so it can be added again.
    add_profile(&store, "a", &["work"]).await;
    assert!(store.opens("a", &app_key("a")).await.unwrap());
}

#[tokio::test]
async fn a_wrong_key_file_is_explained() {
    let database = empty_database().await;
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("a-wrong-key-file");
    let _ = fs::remove_dir_all(&folder); // A failed run leaves it behind.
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
async fn odd_text_from_outside_breaks_nothing() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;

    // Postgres can't hold the first, or look up the second.
    let odd = ["x\0", &"x".repeat(10_000)];
    let names = plain(&[odd[0], odd[1], "y"]);
    store.replace_tools(work, &names).await.unwrap();

    assert_eq!(find(&store, "a", "work__y").await, found("work", "y"));
    for name in odd {
        assert!(!Store::can_hold(name));
        assert_eq!(find(&store, "a", &format!("work__{name}")).await, None);
    }
    assert!(Store::can_hold("y"));
    assert!(!store.opens("a\0", &app_key("a")).await.unwrap());
}
