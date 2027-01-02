use crate::{
    common,
    store::{add_login, add_profile, open},
};

use backend::{
    store::{Found, Store},
    upstream::Speaks,
};
use common::*;
use rmcp::model::Tool;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::collections::{BTreeMap, BTreeSet};

fn tool(name: &str, says: Value) -> Tool {
    let tool = json!({ "name": name, "inputSchema": { "type": "object" }, "annotations": says });
    serde_json::from_value(tool).unwrap()
}

fn reads(name: &str) -> Tool {
    tool(name, json!({ "readOnlyHint": true }))
}

fn changes(name: &str) -> Tool {
    tool(name, json!({ "destructiveHint": false }))
}

async fn switch(store: &Store, profile: &str, login: i64, on: &[&str], off: &[&str]) -> bool {
    let [on, off] =
        [on, off].map(|names| -> Vec<_> { names.iter().map(ToString::to_string).collect() });
    store.switch(profile, login, &on, &off).await.unwrap()
}

async fn is_on(store: &Store, profile: &str, name: &str) -> bool {
    match store.find(profile, name).await.unwrap() {
        Found::Route(route) => {
            assert_eq!(
                name,
                format!("{}__{}", route.login.label, route.name_on_server)
            );
            true
        }
        Found::Off { login } => {
            assert!(name.starts_with(&format!("{login}__")), "{name}: {login}");
            false
        }
        Found::Unknown => panic!("{name} isn't known in {profile}"),
    }
}

async fn offered(store: &Store, profile: &str) -> Vec<String> {
    let tools = store.offered(profile).await.unwrap();
    tools.into_iter().map(|tool| tool.name.into()).collect()
}

#[tokio::test]
async fn every_tool_starts_on_whatever_its_labels_say() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let without_labels = serde_json::from_value(json!({ "name": "bare", "inputSchema": {} }));
    let (read, change, delete) = ("read", "change", "delete");
    let labels = [
        (json!({ "readOnlyHint": true }), read),
        (
            json!({ "readOnlyHint": true, "destructiveHint": true }),
            read,
        ),
        (
            json!({ "readOnlyHint": true, "destructiveHint": false }),
            read,
        ),
        (json!({ "destructiveHint": false }), change),
        (
            json!({ "readOnlyHint": false, "destructiveHint": false }),
            change,
        ),
        (json!({ "readOnlyHint": false }), delete),
        (json!({ "destructiveHint": true }), delete),
        (
            json!({ "idempotentHint": true, "openWorldHint": false }),
            delete,
        ),
        (json!({}), delete),
    ];
    let mut tools = vec![without_labels.unwrap()];
    let mut expected = BTreeMap::from([("bare".to_owned(), delete.to_owned())]);
    for (number, (says, effect)) in labels.into_iter().enumerate() {
        let name = format!("tool-{number}");
        tools.push(tool(&name, says));
        expected.insert(name, effect.to_owned());
    }
    store
        .save_tools(work, 0, &tools, Speaks::New)
        .await
        .unwrap();

    let pool = PgPool::connect(&database.url()).await.unwrap();
    let saved: Vec<(String, String)> = sqlx::query_as("select name, effect from tools")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(saved.into_iter().collect::<BTreeMap<_, _>>(), expected);
    for (name, effect) in expected {
        let on = is_on(&store, "a", &format!("work__{name}")).await;
        assert!(on, "{name} is {effect}");
    }
}

#[tokio::test]
async fn a_tool_that_is_listed_twice_counts_as_the_worse_one() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    for (number, [first, second]) in [[reads("x"), changes("x")], [changes("y"), reads("y")]]
        .into_iter()
        .enumerate()
    {
        let name = ["work__x", "work__y"][number];
        store
            .save_tools(work, 0, &[first, second], Speaks::New)
            .await
            .unwrap();
        assert_eq!(store.can_change("a").await.unwrap(), [name]);
    }
}

#[tokio::test]
async fn a_switch_changes_one_login_in_one_profile() {
    let database = empty_database().await;
    let store = open(&database).await;
    let [work, home] = [
        add_login(&store, "work").await,
        add_login(&store, "home").await,
    ];
    for login in [work, home] {
        store
            .save_tools(login, 0, &[reads("search"), changes("send")], Speaks::New)
            .await
            .unwrap();
    }
    add_profile(&store, "a", &["work", "home"]).await;
    add_profile(&store, "b", &["work"]).await;

    for _ in 0..2 {
        assert!(switch(&store, "a", work, &["search"], &["send"]).await);
        assert!(switch(&store, "b", work, &[], &["search", "send"]).await);
        assert!(switch(&store, "b", work, &["send"], &[]).await);
    }
    let refused: [(&str, i64, &[&str], &[&str]); 8] = [
        ("b", home, &[], &["search"]),
        ("unknown", work, &[], &["search"]),
        ("a", 999, &[], &["search"]),
        ("b", work, &["search", "never listed"], &["send"]),
        ("b", work, &["search"], &["send", "never listed"]),
        ("b", work, &["search", "a\0"], &[]),
        ("b", work, &["search"], &["a\0"]),
        ("b\0", work, &["search"], &[]),
    ];
    for (profile, login, on, off) in refused {
        let switched = switch(&store, profile, login, on, off).await;
        assert!(!switched, "{profile} {login} {on:?} {off:?}");
    }

    for (profile, name, expected) in [
        ("a", "work__search", true),
        ("a", "work__send", false),
        ("a", "home__search", true),
        ("a", "home__send", true),
        ("b", "work__search", false),
        ("b", "work__send", true),
    ] {
        assert_eq!(
            is_on(&store, profile, name).await,
            expected,
            "{name} in {profile}"
        );
    }
}

#[tokio::test]
async fn an_offered_tool_is_as_the_server_gave_it() {
    let database = empty_database().await;
    let store = open(&database).await;
    let [work, home] = [
        add_login(&store, "work").await,
        add_login(&store, "home").await,
    ];
    let schema = json!({
        "type": "object",
        "properties": { "zebra": { "type": "number", "maximum": 1e300 }, "a": { "default": "é\n\\u0000" } },
    });
    let full = json!({
        "name": "search",
        "title": "Search",
        "description": "Looks \\u0000 through\nthe \"messages\"",
        "inputSchema": schema,
        "outputSchema": { "type": "object" },
        "annotations": { "title": "Look", "readOnlyHint": true, "openWorldHint": false },
        "icons": [{ "src": "https://server.example/icon.png" }],
        "_meta": { "server.example/part": [1, null, 2.5] },
    });
    let tools = [
        serde_json::from_value(full.clone()).unwrap(),
        reads("about"),
        changes("send"),
    ];
    store
        .save_tools(work, 0, &tools, Speaks::New)
        .await
        .unwrap();
    store
        .save_tools(home, 0, &[reads("search")], Speaks::New)
        .await
        .unwrap();
    add_profile(&store, "a", &["work", "home"]).await;
    add_profile(&store, "b", &["home"]).await;

    assert_eq!(
        offered(&store, "a").await,
        ["home__search", "work__about", "work__search", "work__send"]
    );
    assert_eq!(offered(&store, "b").await, ["home__search"]);
    assert!(offered(&store, "unknown").await.is_empty());
    let mut expected = full;
    expected["name"] = json!("work__search");
    let found = store.offered("a").await.unwrap().swap_remove(2);
    assert_eq!(serde_json::to_value(found).unwrap(), expected);

    let renamed = tool("search", json!({ "readOnlyHint": true, "title": "New" }));
    store
        .save_tools(home, 0, &[renamed], Speaks::New)
        .await
        .unwrap();
    let changed = store.offered("b").await.unwrap().pop().unwrap();
    assert_eq!(changed.annotations.unwrap().title.unwrap(), "New");
}

#[tokio::test]
async fn a_name_that_two_logins_share_is_not_offered() {
    let database = empty_database().await;
    let store = open(&database).await;
    let mut last = 0;
    for (label, name) in [("a_", "x"), ("a", "_x")] {
        last = add_login(&store, label).await;
        let tools = [reads(name), reads("own")];
        store
            .save_tools(last, 0, &tools, Speaks::New)
            .await
            .unwrap();
    }
    add_profile(&store, "both", &["a_", "a"]).await;
    add_profile(&store, "one", &["a"]).await;
    assert_eq!(offered(&store, "both").await, ["a__own", "a___own"]);
    assert_eq!(offered(&store, "one").await, ["a___x", "a__own"]);

    store
        .save_tools(last, 0, &[reads("own")], Speaks::New)
        .await
        .unwrap();
    assert_eq!(
        offered(&store, "both").await,
        ["a__own", "a___own", "a___x"]
    );
}

#[tokio::test]
async fn a_tool_with_a_zero_in_its_text_is_left_out() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let says = json!({ "readOnlyHint": true });
    let with_a_zero = [
        json!({ "name": "a\0", "inputSchema": {}, "annotations": says }),
        json!({ "name": "b", "description": "b\0", "inputSchema": {}, "annotations": says }),
        json!({ "name": "c", "inputSchema": { "c\0": 1 }, "annotations": says }),
        json!({ "name": "d", "inputSchema": { "enum": [["d\0"]] }, "annotations": says }),
    ];
    let mut tools: Vec<Tool> = with_a_zero
        .into_iter()
        .map(|tool| serde_json::from_value(tool).unwrap())
        .collect();
    tools.push(reads("fine"));
    store
        .save_tools(work, 0, &tools, Speaks::New)
        .await
        .unwrap();
    assert_eq!(offered(&store, "a").await, ["work__fine"]);
}

#[tokio::test]
async fn an_update_from_before_the_switches_leaves_every_tool_on() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "old", &["work"]).await;
    drop(store);
    database.sql(
        "drop table tools_off, tool_switches;
         alter table tools drop definition, drop effect, drop listed;
         alter table logins drop tools_read_at;
         alter table profile_logins drop started;
         delete from _sqlx_migrations where description in ('tools off', 'tool switches');
         update logins set tools_read = true;
         insert into tools (login_id, name, wants_headers)
           select id, unnest(array['search', 'send']), false from logins",
    );

    let store = open(&database).await;
    for name in ["work__search", "work__send"] {
        assert!(is_on(&store, "old", name).await, "{name}");
    }
    assert!(offered(&store, "old").await.is_empty());
    let list = [reads("search"), changes("send")];
    store.save_tools(work, 0, &list, Speaks::New).await.unwrap();
    let now = offered(&store, "old").await;
    assert_eq!(now, ["work__search", "work__send"]);
}

#[tokio::test]
async fn an_update_from_the_first_switches_turns_nothing_on_or_off() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    for profile in ["used", "not used yet"] {
        add_profile(&store, profile, &["work"]).await;
    }
    let list = [reads("search"), changes("send")];
    store.save_tools(work, 0, &list, Speaks::New).await.unwrap();
    drop(store);
    database.sql(
        "drop table tools_off;
         delete from _sqlx_migrations where description = 'tools off';
         update profile_logins set started = true where profile_id = 'used';
         insert into tool_switches (profile_id, login_id, tool, was_read_only)
           select 'used', id, 'search', true from logins",
    );

    let store = open(&database).await;
    assert_eq!(offered(&store, "used").await, ["work__search"]);
    let not_used_yet = offered(&store, "not used yet").await;
    assert_eq!(not_used_yet, ["work__search", "work__send"]);
}

#[tokio::test]
async fn switches_survive_the_version_before() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let list = [reads("search"), changes("send")];
    store.save_tools(work, 0, &list, Speaks::New).await.unwrap();
    assert!(switch(&store, "a", work, &[], &["send"]).await);

    database.sql(
        "delete from tools;
         insert into tools (login_id, name, wants_headers)
           select id, unnest(array['search', 'send']), false from logins",
    );
    store.save_tools(work, 0, &list, Speaks::New).await.unwrap();
    assert_eq!(offered(&store, "a").await, ["work__search"]);
}

#[derive(Default)]
struct Expected {
    listed: BTreeSet<(usize, String)>,
    known: BTreeSet<(usize, String)>,
    members: BTreeSet<(usize, usize)>,
    off: BTreeSet<(usize, usize, String)>,
}

impl Expected {
    fn save(&mut self, login: usize, list: &BTreeSet<String>) {
        self.listed.retain(|(of, _)| *of != login);
        for tool in list {
            self.listed.insert((login, tool.clone()));
            self.known.insert((login, tool.clone()));
        }
    }

    fn on(&self, profile: usize) -> Vec<String> {
        let tools = self.listed.iter().filter(|(login, tool)| {
            self.members.contains(&(profile, *login))
                && !self.off.contains(&(profile, *login, tool.clone()))
        });
        tools
            .map(|(login, tool)| format!("login-{login}__{tool}"))
            .collect()
    }
}

#[tokio::test]
async fn only_a_switch_turns_a_tool_off_or_on() {
    const TOOLS: [&str; 6] = ["a", "b", "c", "d", "e", "f"];
    let database = empty_database().await;
    let store = open(&database).await;
    let mut random = random();
    let mut expected = Expected::default();
    let mut ids = Vec::new();
    for login in 0..5 {
        ids.push(add_login(&store, &format!("login-{login}")).await);
    }
    let mut profiles = 0;

    for step in 0..300 {
        let login = random.usize(..ids.len());
        match random.u8(..10) {
            0 if profiles < 8 => {
                let members: Vec<_> = (0..ids.len()).filter(|_| random.bool()).collect();
                let labels: Vec<_> = members.iter().map(|it| format!("login-{it}")).collect();
                let labels: Vec<_> = labels.iter().map(String::as_str).collect();
                add_profile(&store, &format!("profile-{profiles}"), &labels).await;
                for login in members {
                    expected.members.insert((profiles, login));
                }
                profiles += 1;
            }
            0..=4 => {
                let tools: Vec<_> = TOOLS
                    .iter()
                    .filter_map(|name| {
                        let choices = [Some(reads(name)), Some(changes(name)), None];
                        random.choice(choices).unwrap()
                    })
                    .collect();
                let list = tools.iter().map(|tool| tool.name.to_string()).collect();
                store
                    .save_tools(ids[login], 0, &tools, Speaks::New)
                    .await
                    .unwrap();
                expected.save(login, &list);
            }
            _ if profiles > 0 => {
                let profile = random.usize(..profiles);
                let mut some = || -> Vec<String> {
                    let some = TOOLS.iter().filter(|_| random.u8(..5) == 0);
                    some.map(ToString::to_string).collect()
                };
                let (on, off) = (some(), some());
                let id = format!("profile-{profile}");
                let switched = store.switch(&id, ids[login], &on, &off).await.unwrap();
                let can = expected.members.contains(&(profile, login))
                    && on
                        .iter()
                        .chain(&off)
                        .all(|tool| expected.known.contains(&(login, tool.clone())));
                assert_eq!(switched, can, "step {step}");
                if can {
                    for tool in on {
                        expected.off.remove(&(profile, login, tool));
                    }
                    expected
                        .off
                        .extend(off.into_iter().map(|tool| (profile, login, tool)));
                }
            }
            _ => (),
        }

        for profile in 0..profiles {
            let on = expected.on(profile);
            let id = format!("profile-{profile}");
            assert_eq!(offered(&store, &id).await, on, "step {step}, {id}");
            let name = format!("login-{login}__{}", TOOLS[random.usize(..TOOLS.len())]);
            let found = store.find(&id, &name).await.unwrap();
            assert_eq!(
                matches!(found, Found::Route(_)),
                on.contains(&name),
                "step {step}, {name} in {id}"
            );
        }
    }
    assert!(profiles == 8 && !expected.off.is_empty());
}
