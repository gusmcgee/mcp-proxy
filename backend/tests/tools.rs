use crate::{
    common,
    store::{add_login, add_profile, is_known, open},
};

use backend::store::{Found, Store};
use common::*;
use rmcp::model::Tool;
use serde_json::{Value, json};
use sqlx::PgPool;
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::time::timeout;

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
async fn only_what_the_server_calls_read_only_starts_on() {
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
    store.save_tools(work, &tools).await.unwrap();

    let pool = PgPool::connect(&database.url()).await.unwrap();
    let saved: Vec<(String, String)> = sqlx::query_as("select name, effect from tools")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(saved.into_iter().collect::<BTreeMap<_, _>>(), expected);
    for (name, effect) in expected {
        let on = is_on(&store, "a", &format!("work__{name}")).await;
        assert_eq!(on, effect == read, "{name} is {effect}");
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
        store.save_tools(work, &[first, second]).await.unwrap();
        assert!(!is_on(&store, "a", name).await, "{name}");
    }
}

#[tokio::test]
async fn a_profile_starts_with_the_list_that_is_there_or_the_first_one() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    let list = [reads("search"), changes("send")];

    add_profile(&store, "before", &["work"]).await;
    assert!(!is_known(&store, "before", "work__search").await);
    store.save_tools(work, &list).await.unwrap();
    add_profile(&store, "after", &["work"]).await;
    for profile in ["before", "after"] {
        assert!(is_on(&store, profile, "work__search").await, "{profile}");
        assert!(!is_on(&store, profile, "work__send").await, "{profile}");
    }

    let added_without_a_start =
        "insert into profiles (id) values ('by the version before');
         insert into profile_logins (profile_id, login_id) select 'by the version before', id from logins";
    database.sql(added_without_a_start);
    store.save_tools(work, &list).await.unwrap();
    let on = is_on(&store, "by the version before", "work__search").await;
    assert!(on, "an unchanged list starts a profile too");
}

#[tokio::test]
async fn a_tool_that_comes_later_stays_off() {
    let database = empty_database().await;
    let store = open(&database).await;
    let [work, home] = [
        add_login(&store, "work").await,
        add_login(&store, "home").await,
    ];
    add_profile(&store, "a", &["work", "home"]).await;
    store.save_tools(work, &[reads("search")]).await.unwrap();
    store.save_tools(home, &[]).await.unwrap();

    store
        .save_tools(work, &[reads("search"), reads("count")])
        .await
        .unwrap();
    store.save_tools(home, &[reads("search")]).await.unwrap();

    assert!(is_on(&store, "a", "work__search").await);
    assert!(!is_on(&store, "a", "work__count").await);
    let after_an_empty_list = is_on(&store, "a", "home__search").await;
    assert!(!after_an_empty_list);
}

#[tokio::test]
async fn a_tool_that_stops_being_read_only_turns_off_everywhere() {
    let database = empty_database().await;
    let store = open(&database).await;
    let [work, home] = [
        add_login(&store, "work").await,
        add_login(&store, "home").await,
    ];
    for login in [work, home] {
        store
            .save_tools(login, &[reads("search"), reads("list")])
            .await
            .unwrap();
    }
    for profile in ["a", "b"] {
        add_profile(&store, profile, &["work", "home"]).await;
    }

    store
        .save_tools(work, &[changes("search"), reads("list")])
        .await
        .unwrap();
    for profile in ["a", "b"] {
        assert!(!is_on(&store, profile, "work__search").await);
        assert!(is_on(&store, profile, "work__list").await);
        assert!(is_on(&store, profile, "home__search").await);
    }

    assert!(switch(&store, "a", work, &["search"], &[]).await);
    store
        .save_tools(work, &[tool("search", json!({})), reads("list")])
        .await
        .unwrap();
    assert!(
        is_on(&store, "a", "work__search").await,
        "it wasn't read-only before"
    );
    store
        .save_tools(work, &[reads("search"), reads("list")])
        .await
        .unwrap();
    assert!(
        !is_on(&store, "b", "work__search").await,
        "it only turns on by hand"
    );
    store
        .save_tools(work, &[changes("search"), reads("list")])
        .await
        .unwrap();
    let on = is_on(&store, "a", "work__search").await;
    assert!(!on, "it was read-only in between");
}

#[tokio::test]
async fn a_tool_that_comes_back_is_compared_with_what_it_was() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    let list = [
        reads("same"),
        reads("worse"),
        changes("chosen"),
        changes("other"),
    ];
    store.save_tools(work, &list).await.unwrap();
    add_profile(&store, "a", &["work"]).await;
    assert!(switch(&store, "a", work, &["chosen"], &[]).await);

    store.save_tools(work, &[reads("new")]).await.unwrap();
    add_profile(&store, "made meanwhile", &["work"]).await;
    for name in ["same", "worse", "chosen", "other"] {
        assert!(
            !is_known(&store, "a", &format!("work__{name}")).await,
            "{name}"
        );
    }
    assert!(offered(&store, "a").await.is_empty());
    let switched = switch(&store, "a", work, &["other"], &[]).await;
    assert!(!switched, "a tool that isn't there can't be switched on");

    let back = [
        reads("same"),
        changes("worse"),
        changes("chosen"),
        changes("other"),
    ];
    store.save_tools(work, &back).await.unwrap();
    for (name, expected) in [
        ("same", true),
        ("worse", false),
        ("chosen", true),
        ("other", false),
    ] {
        assert_eq!(
            is_on(&store, "a", &format!("work__{name}")).await,
            expected,
            "{name}"
        );
        let on = is_on(&store, "made meanwhile", &format!("work__{name}")).await;
        assert!(!on, "{name} came after this profile's start");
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
            .save_tools(login, &[reads("search"), changes("send")])
            .await
            .unwrap();
    }
    add_profile(&store, "a", &["work", "home"]).await;
    add_profile(&store, "b", &["work"]).await;

    for _ in 0..2 {
        let switched = switch(&store, "a", work, &["send"], &["search"]).await;
        assert!(switched);
    }
    let refused: [(&str, i64, &[&str], &[&str]); 7] = [
        ("b", home, &[], &["search"]),
        ("unknown", work, &[], &["search"]),
        ("a", 999, &[], &["search"]),
        ("b", work, &["send", "never listed"], &["search"]),
        ("b", work, &["send", "a\0"], &[]),
        ("b", work, &["send"], &["a\0"]),
        ("b\0", work, &["send"], &[]),
    ];
    for (profile, login, on, off) in refused {
        let switched = switch(&store, profile, login, on, off).await;
        assert!(!switched, "{profile} {login} {on:?} {off:?}");
    }

    for (profile, name, expected) in [
        ("a", "work__search", false),
        ("a", "work__send", true),
        ("a", "home__search", true),
        ("a", "home__send", false),
        ("b", "work__search", true),
        ("b", "work__send", false),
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
    store.save_tools(work, &tools).await.unwrap();
    store.save_tools(home, &[reads("search")]).await.unwrap();
    add_profile(&store, "a", &["work", "home"]).await;
    add_profile(&store, "b", &["home"]).await;

    assert_eq!(
        offered(&store, "a").await,
        ["home__search", "work__about", "work__search"]
    );
    assert_eq!(offered(&store, "b").await, ["home__search"]);
    assert!(offered(&store, "unknown").await.is_empty());
    let mut expected = full;
    expected["name"] = json!("work__search");
    let last = store.offered("a").await.unwrap().pop();
    assert_eq!(serde_json::to_value(last.unwrap()).unwrap(), expected);

    let renamed = tool("search", json!({ "readOnlyHint": true, "title": "New" }));
    store.save_tools(home, &[renamed]).await.unwrap();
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
        store.save_tools(last, &tools).await.unwrap();
    }
    add_profile(&store, "both", &["a_", "a"]).await;
    add_profile(&store, "one", &["a"]).await;
    assert_eq!(offered(&store, "both").await, ["a__own", "a___own"]);
    assert_eq!(offered(&store, "one").await, ["a___x", "a__own"]);
    assert_eq!(store.shared_names("both").await.unwrap(), ["a___x"]);

    store.save_tools(last, &[reads("own")]).await.unwrap();
    assert_eq!(
        offered(&store, "both").await,
        ["a__own", "a___own", "a___x"]
    );
    assert!(store.shared_names("both").await.unwrap().is_empty());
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
    store.save_tools(work, &tools).await.unwrap();
    assert_eq!(offered(&store, "a").await, ["work__fine"]);
}

#[tokio::test]
async fn profiles_from_before_the_switches_start_with_only_read_only_tools() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "old", &["work"]).await;
    drop(store);
    database.sql(
        "drop table tool_switches;
         alter table tools drop definition, drop effect, drop listed;
         alter table logins drop tools_read_at;
         alter table profile_logins drop started;
         delete from _sqlx_migrations where description = 'tool switches';
         update logins set tools_read = true;
         insert into tools (login_id, name, wants_headers)
           select id, unnest(array['search', 'send']), false from logins",
    );

    let store = open(&database).await;
    add_profile(&store, "new", &["work"]).await;
    for profile in ["old", "new"] {
        assert!(offered(&store, profile).await.is_empty(), "{profile}");
    }
    store
        .save_tools(work, &[reads("search"), changes("send")])
        .await
        .unwrap();
    for profile in ["old", "new"] {
        assert_eq!(
            offered(&store, profile).await,
            ["work__search"],
            "{profile}"
        );
    }
}

#[tokio::test]
async fn switches_survive_the_version_before() {
    let database = empty_database().await;
    let store = open(&database).await;
    let work = add_login(&store, "work").await;
    add_profile(&store, "a", &["work"]).await;
    let list = [
        reads("search"),
        reads("list"),
        changes("send"),
        changes("remove"),
    ];
    store.save_tools(work, &list).await.unwrap();
    let switched = switch(&store, "a", work, &["send"], &["list"]).await;
    assert!(switched);

    let save_as_the_version_before = || {
        database.sql(
            "delete from tools;
         insert into tools (login_id, name, wants_headers)
           select id, unnest(array['search', 'list', 'send', 'remove']), false from logins",
        );
    };
    save_as_the_version_before();
    store.save_tools(work, &list).await.unwrap();
    assert_eq!(offered(&store, "a").await, ["work__search", "work__send"]);

    save_as_the_version_before();
    let worse = [changes("search"), changes("send")];
    store.save_tools(work, &worse).await.unwrap();
    assert_eq!(offered(&store, "a").await, ["work__send"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_first_list_and_a_new_profile_at_once_dont_miss_each_other() {
    let database = empty_database().await;
    let store = open(&database).await;
    for round in 0..40 {
        let label = format!("login-{round}");
        let login = add_login(&store, &label).await;
        let [one, other] = ["one", "other"].map(|name| format!("{name}-{round}"));
        let list = [reads("search")];
        let labels = [&*label];
        let all = async {
            tokio::join!(
                add_profile(&store, &one, &labels),
                store.save_tools(login, &list),
                add_profile(&store, &other, &labels),
            )
        };
        let (_, saved, _) = timeout(Duration::from_secs(10), all).await.unwrap();
        saved.unwrap();
        for profile in [one, other] {
            let name = format!("{label}__search");
            assert!(is_on(&store, &profile, &name).await, "{name} in {profile}");
        }
    }
}

#[tokio::test]
async fn tests_can_start_with_a_tool_switched_on() {
    let server = TestServer::start(&["work", "home"]).await;
    let proxy = Proxy::start(&server, &logins(&["work", "home"]), &["work"]).await;
    assert_eq!(proxy.tools().await.len(), 2);
    let on = "(select string_agg(profile_id || ' ' || tool, ', ' order by tool) from tool_switches
               where profile_id = '{PROFILE}')";
    let on = on.replace("{PROFILE}", PROFILE);
    let expected = format!("{PROFILE} search, {PROFILE} send");
    assert!(proxy.holds(&format!("{on} = '{expected}'")));
}

#[derive(Default)]
struct Expected {
    was: BTreeMap<(usize, String), bool>,
    listed: BTreeSet<(usize, String)>,
    has_a_list: BTreeSet<usize>,
    members: BTreeSet<(usize, usize)>,
    started: BTreeSet<(usize, usize)>,
    on: BTreeSet<(usize, usize, String)>,
}

impl Expected {
    fn start(&mut self, profile: usize, login: usize) {
        if self.has_a_list.contains(&login) && self.started.insert((profile, login)) {
            for (of, tool) in &self.listed {
                if *of == login && self.was[&(login, tool.clone())] {
                    self.on.insert((profile, login, tool.clone()));
                }
            }
        }
    }

    fn save(&mut self, login: usize, list: &BTreeMap<String, bool>) {
        self.listed.retain(|(of, _)| *of != login);
        self.has_a_list.insert(login);
        for (tool, reads) in list {
            let before = self.was.insert((login, tool.clone()), *reads);
            if before == Some(true) && !reads {
                self.on.retain(|(_, of, name)| (of, name) != (&login, tool));
            }
            self.listed.insert((login, tool.clone()));
        }
        let members = self.members.clone();
        for (profile, _) in members.into_iter().filter(|(_, of)| *of == login) {
            self.start(profile, login);
        }
    }
}

#[tokio::test]
async fn no_tool_is_ever_on_that_shouldnt_be() {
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
                    expected.start(profiles, login);
                }
                profiles += 1;
            }
            0..=4 => {
                let mut list = BTreeMap::new();
                for tool in TOOLS {
                    if random.u8(..4) > 0 {
                        list.insert(tool.to_owned(), random.u8(..3) > 0);
                    }
                }
                let tools: Vec<_> = list
                    .iter()
                    .map(|(tool, read_only)| {
                        if *read_only {
                            reads(tool)
                        } else {
                            changes(tool)
                        }
                    })
                    .collect();
                store.save_tools(ids[login], &tools).await.unwrap();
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
                        .all(|tool| expected.listed.contains(&(login, tool.clone())));
                assert_eq!(switched, can, "step {step}");
                if can {
                    expected
                        .on
                        .extend(on.into_iter().map(|tool| (profile, login, tool)));
                    for tool in off {
                        expected.on.remove(&(profile, login, tool));
                    }
                }
            }
            _ => (),
        }

        for profile in 0..profiles {
            let on = expected.on.iter().filter(|(of, login, tool)| {
                *of == profile && expected.listed.contains(&(*login, tool.clone()))
            });
            let on: Vec<_> = on
                .map(|(_, login, tool)| format!("login-{login}__{tool}"))
                .collect();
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
    assert!(profiles == 8 && !expected.on.is_empty());
}
