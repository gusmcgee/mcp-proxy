use crate::common;

use common::*;
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinSet;

#[tokio::test]
async fn each_login_gets_its_own_call() {
    let server = TestServer::start(&["work", "home"]).await;
    let proxy = Proxy::start(&server, &logins(&["work", "home"]), &["work", "home"]).await;

    let calls = [
        Call::new("work", "search", "invoice"),
        Call::new("home", "search", "recipe"),
    ];
    assert_eq!(proxy.claude_code(&calls), [true, true], "{}", proxy.logs());

    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn many_calls_at_once() {
    let server = TestServer::start(&["work", "home"]).await;
    let proxy =
        Arc::new(Proxy::start(&server, &logins(&["work", "home"]), &["work", "home"]).await);
    let mut random = random();
    let calls: Vec<_> = (0..400)
        .map(|number| {
            let login = random.choice(["work", "home"]).unwrap();
            let tool = random.choice(["send", "search"]).unwrap();
            Call::new(login, tool, &format!("{number}-{:x}", random.u64(..)))
        })
        .collect();

    let mut running = JoinSet::new();
    for call in calls.clone() {
        let proxy = proxy.clone();
        running.spawn(async move { (proxy.call(&call).await, call) });
    }
    for (reply, call) in running.join_all().await {
        let verb = if call.tool == "send" { "sent" } else { "found" };
        let expected = format!("{} {verb} {}", call.login, call.text);
        assert_eq!(
            reply.message["result"]["content"][0]["text"], expected,
            "not the answer that this caller asked for: {reply:?}"
        );
    }

    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn a_mixup_is_noticed() {
    let server = TestServer::start(&["work", "home"]).await;
    let with_swapped_keys = [
        Login {
            label: "work",
            account: "home",
        },
        Login {
            label: "home",
            account: "work",
        },
    ];
    let proxy = Proxy::start(&server, &with_swapped_keys, &["work", "home"]).await;

    let calls = [
        Call::new("work", "search", "invoice"),
        Call::new("home", "search", "recipe"),
    ];
    assert_eq!(proxy.claude_code(&calls), [true, true], "{}", proxy.logs());

    let mistakes = mistakes(&calls, &server.calls().await);
    assert_eq!(mistakes.len(), 2, "{mistakes:?}");
    assert!(
        mistakes
            .iter()
            .all(|mistake| mistake.contains("arrived as")),
        "{mistakes:?}"
    );
}

#[tokio::test]
async fn logins_survive_a_restart() {
    let server = TestServer::start(&["work", "home"]).await;
    let mut proxy = Proxy::start_on(
        postgres_of_its_own().await,
        &Proxy::setup(&server, &logins(&["work", "home"]), &["work", "home"]),
    )
    .await;
    let mut calls = Vec::new();

    for round in ["before", "after"] {
        for login in ["work", "home"] {
            let call = Call::new(login, "send", &format!("{login} {round}"));
            let reply = proxy.call(&call).await;
            assert!(reply.worked(), "{reply:?}");
            calls.push(call);
        }
        proxy.restart().await;
    }

    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn a_wrong_key_is_refused() {
    let server = TestServer::start(&["work", "home"]).await;
    let proxy = Proxy::start(&server, &logins(&["work", "home"]), &["work", "home"]).await;
    let works = proxy
        .call(&Call::new("work", "send", "with the right key"))
        .await;
    assert!(works.worked(), "{works:?}");
    let before = server.record().await;

    let mut headers = vec![
        None,
        Some(String::new()),
        Some("Bearer".into()),
        Some("Bearer ".into()),
        Some(APP_KEY.into()),
        Some(format!("Basic {APP_KEY}")),
        Some(format!("Bearer {APP_KEY}x")),
        Some(format!("Bearer {}", &APP_KEY[..APP_KEY.len() - 1])),
        Some(format!("Bearer {}", APP_KEY.to_uppercase())),
        Some(format!("Bearer {}", key_of("work"))),
        Some(format!("Bearer {PROFILE}")),
        Some(format!("Bearer {OTHER_APP_KEY}")),
    ];
    let mut random = random();
    for _ in 0..50 {
        let mut key = APP_KEY.as_bytes().to_vec();
        let at = random.usize(..key.len());
        key[at] = if key[at] == b'z' { b'y' } else { b'z' };
        headers.push(Some(format!("Bearer {}", String::from_utf8(key).unwrap())));
    }
    for header in headers {
        let call = json!({ "name": "work__send", "arguments": { "text": "with a wrong key" } });
        for (method, parameters) in [("tools/call", call), ("tools/list", json!({}))] {
            let reply = proxy.send(header.as_deref(), method, parameters).await;
            assert_eq!(reply.status, 401, "{method} with {header:?}: {reply:?}");
        }
    }

    assert_eq!(server.record().await, before);
}

#[tokio::test]
async fn a_login_outside_the_profile_is_refused() {
    let server = TestServer::start(&["work", "home", "other"]).await;
    let proxy = Proxy::start(
        &server,
        &logins(&["work", "home", "other"]),
        &["work", "home"],
    )
    .await;
    let mut tools = proxy.tools().await;
    tools.sort();
    assert_eq!(
        tools,
        ["home__search", "home__send", "work__search", "work__send"]
    );
    let works = proxy
        .call(&Call::new("work", "send", "from inside the profile"))
        .await;
    assert!(works.worked(), "{works:?}");
    let before = server.record().await;

    let mut names: Vec<String> = [
        "other__send",
        "OTHER__send",
        "Work__send",
        "send",
        "__send",
        "work",
        "work_send",
        "other__work__send",
        "",
    ]
    .map(Into::into)
    .into();
    let mut random = random();
    for _ in 0..50 {
        let label: String = (0..random.usize(1..=16))
            .map(|_| random.lowercase())
            .collect();
        if !["work", "home"].contains(&&*label) {
            names.push(format!("{label}__send"));
        }
    }
    for name in names {
        let call = json!({ "name": name, "arguments": { "text": "from outside the profile" } });
        let reply = proxy
            .send(Some(&format!("Bearer {APP_KEY}")), "tools/call", call)
            .await;
        assert!(!reply.worked(), "{name}: {reply:?}");
    }

    assert_eq!(server.record().await, before);
}

#[tokio::test]
async fn login_keys_stay_secret() {
    let server = TestServer::start(&["work", "home"]).await;
    let url = server.url();
    let login = |label, url: &str, key: &str| json!({ "label": label, "url": url, "key": key });
    let in_address = |key: &str| format!("{url}?key={key}");
    let logins = [
        login("work", &url, &key_of("work")),
        login("home", &in_address(&key_of("home")), ""),
        login("broken", &url, &key_of("nobody")),
        login("lost", &in_address(&key_of("nobody")), ""),
    ];
    let labels = ["work", "home", "broken", "lost"];
    let profile = json!({ "id": PROFILE, "logins": labels, "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    for login in ["work", "home"] {
        let reply = proxy.call(&Call::new(login, "search", "hello")).await;
        assert!(reply.worked(), "{reply:?}");
    }
    let accounts: Vec<_> = server
        .calls()
        .await
        .into_iter()
        .map(|call| call.account)
        .collect();
    assert_eq!(accounts, [Some("work".into()), Some("home".into())]);
    let mut failures = String::new();
    for login in ["broken", "lost"] {
        let failure = proxy
            .call(&Call::new(login, "search", "never arrives"))
            .await;
        assert!(!failure.worked(), "{failure:?}");
        failures += &failure.text;
    }
    let refused = proxy
        .send(Some("Bearer made-up-key-wrong"), "tools/list", json!({}))
        .await;
    assert_eq!(refused.status, 401);

    let (stored, logs) = (proxy.stored(), proxy.logs());
    assert!(
        stored.contains("broken") && stored.contains(PROFILE),
        "searching this for keys would prove nothing: {stored}"
    );
    assert!(
        logs.contains("listening on"),
        "searching this for keys would prove nothing: {logs}"
    );
    for (place, text) in [
        ("database", stored),
        ("logs", logs),
        ("failure messages", failures + &refused.text),
    ] {
        let found: Vec<_> = text
            .lines()
            .filter(|line| MARKERS.iter().any(|marker| line.contains(marker)))
            .collect();
        assert!(found.is_empty(), "a key is in the {place}: {found:?}");
    }
}

#[tokio::test]
async fn the_first_visit_sets_the_password() {
    let mut proxy = Proxy::start_empty_on(postgres_of_its_own().await).await;
    let code = proxy.code();
    let mut me = Browser::open(&proxy);

    me.fill("One-time code", "a wrong code");
    me.fill("New password", PASSWORD);
    me.press("Set password");
    me.error();
    me.fill("One-time code", &code);
    me.press("Set password");
    me.see("Add server");

    for _ in 0..2 {
        let mut again = Browser::open(&proxy);
        again.fill("Password", PASSWORD);
        again.press("Sign in");
        again.see("Add server");

        let stolen = json!({ "code": code, "password": "made-up-password-8" });
        let reply = proxy.ask("POST", "/api/password", &stolen).await;
        assert_eq!(reply.status, 403, "the code worked again: {reply:?}");
        proxy.restart().await;
    }
    assert_eq!(proxy.code(), code, "it logged another code");
}

#[tokio::test]
async fn the_dashboard_needs_the_password() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Secret plan");
    me.add_server(&server.url(), "notes", "Secret plan");
    me.see_in("Secret plan", "notes");
    let app = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    me.go("/");
    me.see_in("Secret plan", app.name());
    let before = me.text();

    let mut stranger = Browser::open(&proxy);
    let asking = App::new(Kind::Codex, &url);
    let approval = asking.opens().await;
    for page in ["/", &approval] {
        stranger.go(page);
        stranger.see("Password");
        for guess in ["", "wrong", &PASSWORD.to_uppercase()] {
            stranger.fill("Password", guess);
            stranger.press("Sign in");
            stranger.see("Password");
        }
        let text = stranger.text();
        for secret in ["Secret plan", "notes", "Claude Code", "Codex", "/p/"] {
            assert!(!text.contains(secret), "{page} shows {secret:?}:\n{text}");
        }
    }

    let query = approval.split_once('?').unwrap().1;
    let new_login = json!({ "url": server.url(), "name": "theirs", "note": "", "profiles": ["x"] });
    for (method, path, body) in [
        ("GET", "/api/profiles", json!(null)),
        ("POST", "/api/profiles", json!({ "name": "Theirs" })),
        ("POST", "/api/logins", new_login),
        ("DELETE", "/api/apps/1", json!(null)),
        ("GET", &*format!("/api/approval?{query}"), json!(null)),
        (
            "POST",
            "/api/approval",
            json!({ "query": query, "approve": true }),
        ),
    ] {
        let reply = proxy.ask(method, path, &body).await;
        assert_eq!(reply.status, 401, "{method} {path}: {reply:?}");
    }

    me.go("/");
    me.see_in("Secret plan", app.name());
    assert_eq!(me.text(), before);
}

#[tokio::test]
async fn a_server_is_added_by_its_url() {
    let (server, other) = (TestServer::open().await, TestServer::open().await);
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.make_profile("Kitchen");
    let connected_before = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    me.go("/");

    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.add_server(&other.url(), "recipes", "Kitchen");
    me.see_in("Kitchen", "recipes");
    assert!(!me.profile("Garden").contains("recipes"));

    let reads = connected_before.call(&Call::new("notes", "search", "plants"));
    assert!(reads.worked, "{reads:?}\n{}", proxy.logs());
    me.turn_on("Garden", "notes", "send");
    let call = Call::new("notes", "send", "water the plants");
    let outcome = connected_before.call(&call);
    assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
    assert!(outcome.text.contains("open sent water the plants"));
    let elsewhere = connected_before.call(&Call::new("recipes", "send", "wrong profile"));
    assert!(!elsewhere.worked, "{elsewhere:?}");

    let texts: Vec<_> = server
        .calls()
        .await
        .into_iter()
        .map(|call| call.text)
        .collect();
    assert_eq!(texts, [Some("plants".into()), Some(call.text)]);
    assert_eq!(other.calls().await, []);
}

#[tokio::test]
async fn a_server_that_cant_be_used_says_why() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    me.make_profile("Garden");
    let before = server.record().await;

    let address = server.url().replace("http://", "").replace("/mcp", "");
    let (host, port) = address.split_once(':').unwrap();
    let mut urls: Vec<_> = ["127.8.9.1", "0.0.0.0", "[::]", "[::ffff:127.0.0.1]"]
        .map(|name| (format!("http://{name}:{port}/mcp"), "localhost"))
        .into();
    urls.extend([
        (format!("http://{host}:1/mcp"), "can't be reached"),
        ("http://nowhere.invalid/mcp".into(), "can't be reached"),
        (
            proxy.dashboard().replace("localhost", host),
            "isn't an MCP server",
        ),
        (format!("http://{address}/record"), "isn't an MCP server"),
        ("notes".into(), "isn't a web address"),
        ("ftp://example.com/mcp".into(), "isn't a web address"),
    ]);
    for (url, reason) in urls {
        me.go("/");
        me.add_server(&url, "notes", "Garden");
        let error = me.error();
        assert!(error.contains(reason), "{url}: {error}");
        me.go("/");
        me.see_in("Garden", "/p/");
        assert!(!me.profile("Garden").contains("notes"), "{url} was added");
    }
    let asked = server.record().await.len() - before.len();
    assert!(asked <= 2, "an address of this computer was used");

    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
}

#[tokio::test]
async fn an_app_signs_in_through_the_browser() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.turn_on("Garden", "notes", "send");

    for kind in [Kind::ClaudeCode, Kind::Codex] {
        let app = App::new(kind, &url);
        let call = Call::new("notes", "send", app.name());
        let early = app.call(&call);
        assert!(!early.worked, "it worked before I approved: {early:?}");

        app.sign_in(&mut me).await;
        let outcome = app.call(&call);
        assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
        me.go("/");
        me.see_in("Garden", app.name());
    }

    let texts: Vec<_> = server
        .calls()
        .await
        .into_iter()
        .map(|call| call.text.unwrap())
        .collect();
    assert_eq!(texts, ["Claude Code", "Codex"]);
}

#[tokio::test]
async fn an_app_stays_signed_in() {
    let server = TestServer::open().await;
    let mut proxy = Proxy::start_empty_on(postgres_of_its_own().await).await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.turn_on("Garden", "notes", "send");
    let apps = [
        App::signed_in(Kind::ClaudeCode, &url, &mut me).await,
        App::signed_in(Kind::Codex, &url, &mut me).await,
    ];
    let first = apps[0].token();

    for time in ["at first", "after an hour", "after a restart", "after both"] {
        match time {
            "after an hour" => {
                proxy.wait_an_hour();
                let reply = Proxy::list_tools(&url, &first).await;
                assert_eq!(reply.status, 401, "an hour changed nothing: {reply:?}");
            }
            "after a restart" => proxy.restart().await,
            "after both" => {
                proxy.wait_an_hour();
                proxy.restart().await;
            }
            _ => (),
        }
        for app in &apps {
            let outcome = app.call(&Call::new("notes", "send", time));
            assert!(outcome.worked, "{time}: {outcome:?}\n{}", proxy.logs());
            assert!(!app.wants_to_sign_in(), "{} {time}", app.name());
        }
    }
    assert_eq!(server.calls().await.len(), 8);
}

#[tokio::test]
async fn an_app_only_gets_its_profile() {
    let (server, other) = (TestServer::open().await, TestServer::open().await);
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let mine = me.make_profile("Garden");
    let theirs = me.make_profile("Kitchen");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.add_server(&other.url(), "recipes", "Kitchen");
    me.see_in("Kitchen", "recipes");
    let garden = App::signed_in(Kind::ClaudeCode, &mine, &mut me).await;
    let kitchen = App::signed_in(Kind::ClaudeCode, &theirs, &mut me).await;
    for (url, app) in [(&mine, &garden), (&theirs, &kitchen)] {
        let reply = Proxy::list_tools(url, &app.token()).await;
        assert!(reply.message["result"]["tools"].is_array(), "{reply:?}");
    }
    let before = (server.record().await, other.record().await);

    for (url, app) in [(&theirs, &garden), (&mine, &kitchen)] {
        let authorization = format!("Bearer {}", app.token());
        let headers = [("authorization", &*authorization)];
        for name in ["notes__send", "recipes__send"] {
            let call = json!({ "name": name, "arguments": { "text": "wrong profile" } });
            let reply = Proxy::send_to(url, &headers, "tools/call", call).await;
            assert_eq!(reply.status, 401, "{name}: {reply:?}");
        }
        let reply = Proxy::list_tools(url, &app.token()).await;
        assert_eq!(reply.status, 401, "{reply:?}");
    }

    assert_eq!((server.record().await, other.record().await), before);
}

#[tokio::test]
async fn a_removed_app_is_cut_off() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.turn_on("Garden", "notes", "send");
    let removed = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    let kept = App::signed_in(Kind::Codex, &url, &mut me).await;
    for app in [&removed, &kept] {
        assert!(app.call(&Call::new("notes", "send", "before")).worked);
    }
    let token = removed.token();

    me.go("/");
    me.remove_app("Garden", removed.name());
    let before = server.record().await;
    let reply = Proxy::list_tools(&url, &token).await;
    assert_eq!(reply.status, 401, "{reply:?}");
    let refused = removed.call(&Call::new("notes", "send", "after"));
    assert!(!refused.worked, "{refused:?}");
    assert_eq!(server.record().await, before);

    let works = kept.call(&Call::new("notes", "send", "after"));
    assert!(works.worked, "{works:?}\n{}", proxy.logs());
    me.go("/");
    me.see_in("Garden", kept.name());
    assert!(!me.profile("Garden").contains(removed.name()));
}

#[tokio::test]
async fn a_prompt_waits_for_my_answer() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.turn_on("Garden", "notes", "delete");
    me.turn_on("Garden", "notes", "send");
    let other = App::signed_in(Kind::Codex, &url, &mut me).await;
    other
        .call_and_stay(&Call::new("notes", "send", "hello"))
        .await;

    let mut deleted = Vec::new();
    for kind in [Kind::ClaudeCode, Kind::Codex] {
        let app = App::signed_in(kind, &url, &mut me).await;
        let mut call = app.begin(&Call::new("notes", "delete", app.name()));
        let expected = format!("[notes] Delete {}?", app.name());
        assert_eq!(app.prompt().await, expected);
        assert!(call.waits());
        assert_eq!(server.deleted().await, deleted, "it didn't wait");

        app.answer("accept");
        let outcome = call.outcome();
        assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
        deleted.push(app.name().to_owned());
        assert_eq!(server.deleted().await, deleted);
        assert_eq!(app.prompts().len(), 1);
    }
    assert_eq!(
        other.prompts(),
        [""; 0],
        "an app that only stayed connected was asked too"
    );
}

#[tokio::test]
async fn a_declined_prompt_does_nothing() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.turn_on("Garden", "notes", "delete");

    for kind in [Kind::ClaudeCode, Kind::Codex] {
        let app = App::signed_in(kind, &url, &mut me).await;
        let call = app.begin(&Call::new("notes", "delete", "declined"));
        app.prompt().await;
        app.answer("decline");
        let outcome = call.outcome();
        assert!(!outcome.text.contains("deleted"), "{outcome:?}");

        let mut call = app.begin(&Call::new("notes", "delete", "never answered"));
        wait_for("The second prompt", async || app.prompts().get(1).cloned()).await;
        assert!(call.waits());
        app.leave(call);
    }

    let app = App::signed_in(Kind::Codex, &url, &mut me).await;
    let call = app.begin(&Call::new("notes", "delete", "approved"));
    app.prompt().await;
    app.answer("accept");
    assert!(call.outcome().worked, "{}", proxy.logs());
    assert_eq!(
        server.deleted().await,
        ["approved"],
        "an approval counted for another app's call, or a call ran without one"
    );
}

#[tokio::test]
async fn an_app_has_the_name_i_gave_it() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.turn_on("Garden", "notes", "send");
    let laptop = App::signed_in_as("laptop", Kind::ClaudeCode, &url, &mut me).await;
    let desk = App::signed_in_as("desk", Kind::ClaudeCode, &url, &mut me).await;
    for app in [&laptop, &desk] {
        let outcome = app.call(&Call::new("notes", "send", "before"));
        assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
    }
    me.go("/");
    me.see_in("Garden", "laptop");
    me.see_in("Garden", "desk");

    me.remove_app("Garden", "laptop");
    let before = server.calls().await;
    let refused = laptop.call(&Call::new("notes", "send", "from the laptop"));
    assert!(!refused.worked, "{refused:?}");
    assert_eq!(server.calls().await, before);
    let works = desk.call(&Call::new("notes", "send", "from the desk"));
    assert!(works.worked, "{works:?}\n{}", proxy.logs());
    me.go("/");
    me.see_in("Garden", "desk");
    assert!(!me.profile("Garden").contains("laptop"));
}

#[tokio::test(flavor = "multi_thread")]
async fn other_local_pages_cant_use_the_dashboard() {
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    me.make_profile("Garden");
    let program = OtherProgram::start(&proxy).await;

    me.go(&program.url);
    me.see(TRIED);
    let text = me.text();
    assert!(!text.contains("Garden"), "it can read my profiles:\n{text}");

    let heard = program.heard();
    assert!(!heard.is_empty());
    for headers in heard {
        let list = proxy.ask_with(headers.clone(), "GET", "/api/profiles", &json!(null));
        let list = list.await;
        assert_eq!(list.status, 401, "{headers:?} opens it: {list:?}");
    }

    me.go("/");
    me.see_in("Garden", "/p/");
    assert!(!me.text().contains("Theirs"));
}

fn logins_with_tools(shown: &[String]) -> BTreeSet<&str> {
    let split = shown.iter().map(|name| name.split_once("__").unwrap());
    split.map(|(login, _)| login).collect()
}

#[tokio::test]
async fn a_profile_shows_only_its_logins() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let both = me.make_profile("Garden");
    for login in ["work", "home"] {
        me.add_server(&server.url(), login, "Garden");
        me.see_in("Garden", login);
    }
    let one = me.make_profile("Office");
    me.add_login("Office", "work");
    assert!(!me.profile("Office").contains("home"));

    let (gardener, clerk) = (proxy.key_for(&both), proxy.key_for(&one));
    let shown = Proxy::tools_of(&both, &gardener).await;
    assert_eq!(logins_with_tools(&shown), ["home", "work"].into());
    let home = Call::new("home", "search", "from the garden");
    assert!(Proxy::call_at(&both, &gardener, &home).await.worked());

    let shown = Proxy::tools_of(&one, &clerk).await;
    assert_eq!(logins_with_tools(&shown), ["work"].into());
    let before = server.calls().await;
    let home = Call::new("home", "search", "from the office");
    let refused = Proxy::call_at(&one, &clerk, &home).await;
    assert!(!refused.worked(), "{refused:?}");
    assert_eq!(server.calls().await, before);
    let work = Call::new("work", "search", "from the office");
    assert!(Proxy::call_at(&one, &clerk, &work).await.worked());

    me.take_out("Garden", "home");
    assert!(!me.profile("Garden").contains("home"));
    let shown = Proxy::tools_of(&both, &gardener).await;
    assert_eq!(logins_with_tools(&shown), ["work"].into());
    let before = server.calls().await;
    let home = Call::new("home", "search", "after it was taken out");
    let refused = Proxy::call_at(&both, &gardener, &home).await;
    assert!(!refused.worked(), "{refused:?}");
    assert_eq!(server.calls().await, before);
    let work = Call::new("work", "search", "still there");
    assert!(Proxy::call_at(&both, &gardener, &work).await.worked());
}

#[tokio::test]
async fn every_tool_is_on_at_first() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let harmless_change = json!({ "readOnlyHint": false, "destructiveHint": false });
    server.says("save", harmless_change).await;
    server
        .says("wipe", json!({ "destructiveHint": true }))
        .await;
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");

    let all = [
        "delete",
        "delete_all",
        "save",
        "search",
        "send",
        "visit",
        "wipe",
    ];
    let mut switches = me.switches("Garden", "notes");
    switches.sort();
    assert_eq!(switches, all.map(|tool| (tool.to_owned(), true)));

    let app = proxy.key_for(&url);
    let shown = Proxy::tools_of(&url, &app).await;
    assert_eq!(shown, all.map(|tool| format!("notes__{tool}")));
    for tool in all {
        Proxy::call_at(&url, &app, &Call::new("notes", tool, "on")).await;
    }
    let tools: Vec<_> = server.calls().await.into_iter().map(|it| it.tool).collect();
    assert_eq!(tools, all.map(|tool| Some(tool.into())));
}

#[tokio::test]
async fn a_switch_works_at_once() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    let app = old_app::OldApp::open_at(&url, &proxy.key_for(&url)).await;
    assert!(app.tools().await.contains(&"notes__search".into()));
    let search = |text: &str| Call::new("notes", "search", text);
    let (worked, answer) = app.try_call(&search("on")).await;
    assert!(worked, "{answer}");

    me.turn_off("Garden", "notes", "search");
    let before = server.calls().await;
    let (worked, answer) = app.try_call(&search("off")).await;
    assert!(!worked && answer.contains("switched off"), "{answer}");
    assert_eq!(server.calls().await, before);

    me.turn_on("Garden", "notes", "search");
    let (worked, answer) = app.try_call(&search("on again")).await;
    assert!(worked, "{answer}");
    let texts: Vec<_> = server.calls().await.into_iter().map(|it| it.text).collect();
    assert_eq!(texts, [Some("on".into()), Some("on again".into())]);
}

#[tokio::test]
async fn a_switch_is_for_one_profile() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let garden = me.make_profile("Garden");
    let kitchen = me.make_profile("Kitchen");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.add_login("Kitchen", "notes");
    me.turn_off("Garden", "notes", "search");

    let (gardener, cook) = (proxy.key_for(&garden), proxy.key_for(&kitchen));
    for (profile, url, app, on) in [
        ("Garden", &garden, &gardener, false),
        ("Kitchen", &kitchen, &cook, true),
    ] {
        let switches = me.switches(profile, "notes");
        assert!(switches.contains(&("search".into(), on)), "{switches:?}");
        let shown = Proxy::tools_of(url, app).await;
        assert_eq!(shown.contains(&"notes__search".into()), on, "{shown:?}");
        let reply = Proxy::call_at(url, app, &Call::new("notes", "search", profile)).await;
        assert_eq!(reply.worked(), on, "{reply:?}");
    }
    let texts: Vec<_> = server.calls().await.into_iter().map(|it| it.text).collect();
    assert_eq!(texts, [Some("Kitchen".into())]);
}

async fn switches_once(
    me: &mut Browser,
    what: &str,
    arrived: impl Fn(&BTreeMap<String, bool>) -> bool,
) -> BTreeMap<String, bool> {
    wait_for(what, async || {
        let switches = me.switches("Garden", "notes").into_iter().collect();
        arrived(&switches).then_some(switches)
    })
    .await
}

#[tokio::test]
async fn a_new_tool_starts_on() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let garden = me.make_profile("Garden");
    let kitchen = me.make_profile("Kitchen");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.add_login("Kitchen", "notes");
    let (gardener, cook) = (proxy.key_for(&garden), proxy.key_for(&kitchen));
    for (url, app) in [(&garden, &gardener), (&kitchen, &cook)] {
        let shown = Proxy::tools_of(url, app).await;
        assert!(shown.contains(&"notes__search".into()), "{shown:?}");
    }

    let new = ["count", "wipe"];
    server.says("count", json!({ "readOnlyHint": true })).await;
    server.says("wipe", json!({})).await;
    proxy.wait(61);
    switches_once(&mut me, "The new tools", |switches| {
        new.iter().all(|tool| switches.contains_key(*tool))
    })
    .await;
    for (profile, url, app) in [("Garden", &garden, &gardener), ("Kitchen", &kitchen, &cook)] {
        let switches = me.switches(profile, "notes");
        let shown = Proxy::tools_of(url, app).await;
        for tool in new {
            let on = (tool.to_owned(), true);
            assert!(switches.contains(&on), "{tool} in {profile}: {switches:?}");
            let call = Call::new("notes", tool, profile);
            assert!(shown.contains(&call.name()), "{profile}: {shown:?}");
            let works = Proxy::call_at(url, app, &call).await;
            assert!(works.worked(), "{works:?}");
        }
    }
    assert_eq!(server.calls().await.len(), 4);
}

#[tokio::test]
async fn a_switch_stays_as_i_left_it() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let (reads, deletes) = (json!({ "readOnlyHint": true }), json!({}));
    server.says("wipe", deletes.clone()).await;
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.turn_off("Garden", "notes", "wipe");
    let app = proxy.key_for(&url);
    let only_search_is_on = async |switches: BTreeMap<String, bool>, time: &str| {
        for (tool, on) in [("wipe", false), ("search", true)] {
            assert_eq!(switches[tool], on, "{tool} {time}");
            let call = Call::new("notes", tool, time);
            let shown = Proxy::tools_of(&url, &app).await;
            assert_eq!(shown.contains(&call.name()), on, "{time}: {shown:?}");
            let reply = Proxy::call_at(&url, &app, &call).await;
            assert_eq!(reply.worked(), on, "{time}: {reply:?}");
        }
    };

    server.says("wipe", reads.clone()).await;
    server.says("search", deletes.clone()).await;
    server.says("comes_with_the_change", json!({})).await;
    proxy.wait(61);
    let switches = switches_once(&mut me, "The change", |switches| {
        switches.contains_key("comes_with_the_change")
    })
    .await;
    only_search_is_on(switches, "after the change").await;

    for tool in ["wipe", "search"] {
        server.removes(tool).await;
    }
    proxy.wait(61);
    switches_once(&mut me, "The list without them", |switches| {
        !switches.contains_key("wipe") && !switches.contains_key("search")
    })
    .await;
    server.says("wipe", reads).await;
    server.says("search", deletes).await;
    proxy.wait(61);
    let switches = switches_once(&mut me, "The list with them", |switches| {
        switches.contains_key("wipe") && switches.contains_key("search")
    })
    .await;
    only_search_is_on(switches, "when they're back").await;

    let tools: Vec<_> = server.calls().await.into_iter().map(|it| it.tool).collect();
    assert_eq!(tools, [Some("search".into()), Some("search".into())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn one_slow_server_holds_up_nobody() {
    let (good, slow, never) = (
        TestServer::open().await,
        TestServer::open().await,
        TestServer::open().await,
    );
    never.stop_answering().await;
    let login = |label: &str, server: &TestServer| json!({ "label": label, "url": server.url(), "key": "" });
    let profile =
        json!({ "id": PROFILE, "logins": ["good", "slow", "never"], "key": APP_KEY, "tools": {} });
    let logins = [
        login("good", &good),
        login("slow", &slow),
        login("never", &never),
    ];
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    let known = wait_for("The first list", async || {
        let mut tools = proxy.tools().await;
        tools.sort();
        (logins_with_tools(&tools) == ["good", "slow"].into()).then_some(tools)
    })
    .await;

    slow.stop_answering().await;
    let before = slow.record().await.len();
    proxy.wait(61);
    let proxy = Arc::new(proxy);
    let mut stuck = JoinSet::new();
    for login in ["slow", "never"] {
        let proxy = proxy.clone();
        let call = Call::new(login, "search", "gets no answer");
        stuck.spawn(async move { proxy.call(&call).await });
    }
    wait_for("The call that gets stuck", async || {
        (slow.record().await.len() > before).then_some(())
    })
    .await;
    for round in 0..5 {
        let start = Instant::now();
        let mut tools = proxy.tools().await;
        tools.sort();
        assert_eq!(tools, known);
        let call = Call::new("good", "search", &format!("round {round}"));
        let works = proxy.call(&call).await;
        assert!(works.worked(), "{works:?}");
        let time = start.elapsed();
        assert!(time < Duration::from_secs(3), "it took {time:?}");
        proxy.wait(61);
    }
    assert_eq!(good.calls().await.len(), 5);

    slow.answer_again().await;
    let works = proxy.call(&Call::new("slow", "search", "back")).await;
    assert!(works.worked(), "{works:?}");
}

#[tokio::test]
async fn a_localhost_server_works() {
    let open = TestServer::on_this_computer(false).await;
    let locked = TestServer::on_this_computer(true).await;
    assert!(open.url().starts_with("http://localhost:"));
    let mut proxy = Proxy::start_empty_on(postgres_of_its_own().await).await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&open.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    let error = me.add_key(&locked.url(), &key_of("work"), "mail", "Garden");
    assert_eq!(error, None);
    assert!(me.login("mail").contains(locked.address()));

    let app = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    for time in ["before", "after a restart"] {
        for login in ["notes", "mail"] {
            let outcome = app.call(&Call::new(login, "search", time));
            assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
        }
        proxy.restart().await;
    }
    for (server, account) in [(&open, "open"), (&locked, "work")] {
        let calls = server.calls().await;
        let accounts: Vec<_> = calls.iter().map(|call| call.account.as_deref()).collect();
        assert_eq!(accounts, [Some(account); 2]);
    }
}

#[tokio::test]
async fn a_key_signs_me_in() {
    let server = TestServer::locked().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let wrong = me.add_key(&server.url(), "made-up-key-wrong", "mail", "Garden");
    assert!(wrong.is_some(), "it took a wrong key");
    assert!(!me.logins().contains("mail"));

    let error = me.add_key(&server.url(), &key_of("work"), "mail", "Garden");
    assert_eq!(error, None);
    let app = proxy.key_for(&url);
    let call = Call::new("mail", "search", "invoice");
    let reply = Proxy::call_at(&url, &app, &call).await;
    assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());
    let accounts: Vec<_> = server
        .calls()
        .await
        .into_iter()
        .map(|it| it.account)
        .collect();
    assert_eq!(accounts, [Some("work".into())]);

    let mut later = Browser::signed_in(&proxy);
    later.go("/");
    later.see_in("Garden", "mail");
    assert!(later.login("mail").contains(server.address()));
    let received = later.received();
    assert!(received.contains("mail"), "{received}");
    assert_eq!(secrets_in(&received), [""; 0]);
    assert_eq!(secrets_in(&proxy.stored()), [""; 0]);
}

#[tokio::test]
async fn a_deleted_login_is_gone() {
    let server = TestServer::locked().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let garden = me.make_profile("Garden");
    let kitchen = me.make_profile("Kitchen");
    let apps = [
        (&garden, proxy.key_for(&garden)),
        (&kitchen, proxy.key_for(&kitchen)),
    ];
    let before = proxy.sealed();
    let add = |me: &mut Browser, name: &str| {
        let error = me.add_key(&server.url(), &key_of("work"), name, "Garden");
        assert_eq!(error, None);
    };
    add(&mut me, "mail");
    let its_own: BTreeSet<_> = proxy.sealed().difference(&before).cloned().collect();
    assert!(!its_own.is_empty(), "its key isn't in the database");
    add(&mut me, "stays");
    me.add_login("Kitchen", "mail");
    let call = |login| Call::new(login, "search", "invoice");
    for (url, app) in &apps {
        let works = Proxy::call_at(url, app, &call("mail")).await;
        assert!(works.worked(), "{works:?}");
    }

    me.delete_login("mail");
    let reached = server.calls().await;
    for (url, app) in &apps {
        let refused = Proxy::call_at(url, app, &call("mail")).await;
        assert!(!refused.worked(), "{refused:?}");
        let shown = Proxy::tools_of(url, app).await;
        assert!(!shown.contains(&"mail__search".into()), "{shown:?}");
    }
    assert_eq!(server.calls().await, reached);
    me.go("/");
    me.see_in("Garden", "stays");
    for profile in ["Garden", "Kitchen"] {
        me.see_in(profile, "/p/");
        assert!(!me.profile(profile).contains("mail"));
    }
    let left = proxy.sealed();
    assert!(left.is_disjoint(&its_own), "its key is still there");

    let works = Proxy::call_at(&garden, &apps[0].1, &call("stays")).await;
    assert!(works.worked(), "{works:?}");
    add(&mut me, "mail");
    assert_eq!(Proxy::tools_of(&kitchen, &apps[1].1).await, [""; 0]);
}

#[tokio::test]
async fn a_server_thats_down_isnt_a_lost_login() {
    let server = TestServer::locked().await;
    let mut proxy = Proxy::start_empty_on(postgres_of_its_own().await).await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let error = me.add_key(&server.url(), &key_of("work"), "mail", "Garden");
    assert_eq!(error, None);
    let app = proxy.key_for(&url);
    let call = |text: &str| Call::new("mail", "search", text);
    let works = Proxy::call_at(&url, &app, &call("before")).await;
    assert!(works.worked(), "{works:?}");

    server.go_down();
    for time in ["at once", "after a restart"] {
        let fails = Proxy::call_at(&url, &app, &call(time)).await;
        assert!(!fails.worked(), "{time}: {fails:?}");
        assert!(fails.text.contains("can't be reached"), "{fails:?}");
        assert!(fails.text.contains("mail"), "{fails:?}");
        assert!(!fails.text.to_lowercase().contains("sign in"), "{fails:?}");
        me.go("/");
        me.see_in("Garden", "Can't reach");
        assert!(!me.profile("Garden").contains("Needs sign-in"));
        assert!(!me.login("mail").contains("Needs sign-in"));
        proxy.restart().await;
    }

    server.come_back();
    let works = Proxy::call_at(&url, &app, &call("back")).await;
    assert!(works.worked(), "{works:?}");
    me.go("/");
    me.see_in("Garden", "mail");
    assert!(!me.profile("Garden").contains("Can't reach"));
    let texts: Vec<_> = server.calls().await.into_iter().map(|it| it.text).collect();
    assert_eq!(texts, [Some("before".into()), Some("back".into())]);
}

#[tokio::test]
async fn i_sign_in_on_the_servers_page() {
    let server = SignInServer::start(Habits::default()).await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.start_sign_in(&server.url(), "mail", "Garden");
    me.see("Test server");
    me.pick_account("work");
    me.see("work@example.com");

    let mut window = Browser::signed_in(&proxy);
    assert!(!window.logins().contains("mail"), "it's saved already");
    me.keep_login();
    assert!(window.login("mail").contains("work@example.com"));

    let app = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    let outcome = app.call(&Call::new("mail", "search", "invoice"));
    assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
    let accounts: Vec<_> = server
        .calls()
        .await
        .into_iter()
        .map(|it| it.account)
        .collect();
    assert_eq!(accounts, [Some("work".into())]);
}

#[tokio::test]
async fn two_accounts_on_one_server() {
    let server = SignInServer::start(Habits::default()).await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.sign_in_to(&server, "work", "Garden");
    me.sign_in_to(&server, "home", "Garden");

    let app = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    let calls = [
        Call::new("work", "search", "invoice"),
        Call::new("home", "search", "recipe"),
    ];
    for call in &calls {
        let outcome = app.call(call);
        assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
    }
    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn the_wrong_account_is_refused() {
    let server = SignInServer::start(Habits::default()).await;
    let mut proxy = Proxy::start_empty_on(postgres_of_its_own().await).await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.sign_in_to(&server, "work", "Garden");
    let app = proxy.key_for(&url);

    me.sign_in_again("work");
    me.pick_account("home");
    let error = me.error();
    assert!(error.contains("home@example.com"), "{error}");
    let login = me.login("work");
    assert!(login.contains("work@example.com"), "{login}");
    assert!(!login.contains("home@example.com"), "{login}");

    let mut calls = Vec::new();
    for time in ["at once", "after a restart", "after an hour"] {
        match time {
            "after a restart" => proxy.restart().await,
            "after an hour" => {
                server.wait(3601).await;
                proxy.wait(3601);
            }
            _ => (),
        }
        let call = Call::new("work", "search", time);
        let reply = Proxy::call_at(&url, &app, &call).await;
        assert!(reply.worked(), "{time}: {reply:?}\n{}", proxy.logs());
        calls.push(call);
    }
    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn an_unknown_account_asks_me() {
    let who = Who::Nobody;
    let server = SignInServer::start(Habits {
        who,
        ..Habits::default()
    })
    .await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let mut window = Browser::signed_in(&proxy);
    let url = me.make_profile("Garden");
    for (login, account) in [("office", "work"), ("cottage", "home")] {
        me.start_sign_in(&server.url(), login, "Garden");
        me.pick_account(account);
        me.see("account not confirmed");
        if login == "cottage" {
            assert!(me.text().contains("office"), "{}", me.text());
        }
        assert!(!window.logins().contains(login), "it's saved already");
        me.keep_login();
        window.login(login);
    }

    let app = proxy.key_for(&url);
    let mut meant = Vec::new();
    for (login, account) in [("office", "work"), ("cottage", "home")] {
        let reply = Proxy::call_at(&url, &app, &Call::new(login, "search", login)).await;
        assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());
        meant.push(Call::new(account, "search", login));
    }
    assert_eq!(mistakes(&meant, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn the_same_account_twice_is_noticed() {
    let can_ask_for_the_account = false;
    let server = SignInServer::start(Habits {
        can_ask_for_the_account,
        ..Habits::default()
    })
    .await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.sign_in_as(&server, "work", "office", "Garden");

    me.start_sign_in(&server.url(), "home", "Garden");
    let error = me.error();
    assert!(error.contains("office"), "{error}");
    assert!(!me.logins().contains("home"));

    me.sign_out_at(&server);
    me.sign_in_to(&server, "home", "Garden");
    let app = proxy.key_for(&url);
    let mut meant = Vec::new();
    for (login, account) in [("office", "work"), ("home", "home")] {
        let reply = Proxy::call_at(&url, &app, &Call::new(login, "search", login)).await;
        assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());
        meant.push(Call::new(account, "search", login));
    }
    assert_eq!(mistakes(&meant, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn my_own_client_id_signs_me_in() {
    let apps_register_themselves = false;
    let server = SignInServer::start(Habits {
        apps_register_themselves,
        ..Habits::default()
    })
    .await;
    let mut proxy = Proxy::start_empty_on(postgres_of_its_own().await).await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let callback = me.callback_to_enter(&server.url());
    let (id, secret) = server.enter_app_by_hand(&callback).await;
    me.start_with_client(&id, &secret, "work", "Garden");
    me.pick_account("work");
    me.see("work@example.com");
    me.keep_login();
    assert_eq!(secrets_in(&me.received()), [""; 0]);

    let app = proxy.key_for(&url);
    let mut calls = Vec::new();
    for time in ["at once", "after an hour", "after an hour and a restart"] {
        if time != "at once" {
            server.wait(3601).await;
            proxy.wait(3601);
        }
        if time.ends_with("restart") {
            proxy.restart().await;
        }
        let call = Call::new("work", "search", time);
        let reply = Proxy::call_at(&url, &app, &call).await;
        assert!(reply.worked(), "{time}: {reply:?}\n{}", proxy.logs());
        calls.push(call);
    }
    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn leaving_the_sign_in_saves_nothing() {
    let server = SignInServer::start(Habits::default()).await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");

    me.start_sign_in(&server.url(), "work", "Garden");
    me.see("Test server");
    assert!(!me.logins().contains("work"));
    me.start_sign_in(&server.url(), "work", "Garden");
    me.say_no();
    me.error();
    assert!(!me.logins().contains("work"));
    me.start_sign_in(&server.url(), "work", "Garden");
    me.pick_account("work");
    me.see("work@example.com");
    assert!(!me.logins().contains("work"));
    let app = proxy.key_for(&url);
    assert_eq!(Proxy::tools_of(&url, &app).await, [""; 0]);

    me.sign_in_to(&server, "work", "Garden");
    let call = Call::new("work", "search", "invoice");
    let reply = Proxy::call_at(&url, &app, &call).await;
    assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());
}

#[tokio::test(flavor = "multi_thread")]
async fn access_renews_itself() {
    let server = SignInServer::start(Habits::default()).await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.sign_in_to(&server, "work", "Garden");
    let app = proxy.key_for(&url);
    let mut calls = vec![Call::new("work", "search", "first")];
    let works = Proxy::call_at(&url, &app, &calls[0]).await;
    assert!(works.worked(), "{works:?}");
    assert_eq!(server.renewals().await, 0);

    for (round, knows) in [(1, true), (2, false)] {
        server.wait(3601).await;
        if knows {
            proxy.wait(3601);
        }
        server.hold_renewals().await;
        let mut running = JoinSet::new();
        for number in 0..30 {
            let call = Call::new("work", "search", &format!("{round}-{number}"));
            calls.push(call.clone());
            let (url, app) = (url.clone(), app.clone());
            running.spawn(async move { Proxy::call_at(&url, &app, &call).await });
        }
        wait_for("The renewal", async || {
            (server.renewals().await == round).then_some(())
        })
        .await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        server.release_renewals().await;
        for reply in running.join_all().await {
            assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());
        }
        assert_eq!(server.renewals().await, round);
    }
    let mut arrived = server.calls().await;
    arrived.retain(|call| call.account.is_some());
    assert_eq!(mistakes(&calls, &arrived), [""; 0]);
}

#[tokio::test]
async fn a_restart_keeps_me_signed_in() {
    let server = SignInServer::start(Habits::default()).await;
    let mut proxy = Proxy::start_empty_on(postgres_of_its_own().await).await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.sign_in_to(&server, "work", "Garden");
    me.sign_in_to(&server, "home", "Garden");
    let app = proxy.key_for(&url);
    let people = async || {
        let visits = server.visits().await;
        visits
            .iter()
            .filter(|visit| visit.path == "/authorize")
            .count()
    };
    let before = people().await;

    let mut calls = Vec::new();
    for time in ["once", "twice"] {
        server.wait(3601).await;
        proxy.wait(3601);
        proxy.restart().await;
        for login in ["work", "home"] {
            let call = Call::new(login, "search", &format!("{login} {time}"));
            let reply = Proxy::call_at(&url, &app, &call).await;
            assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());
            calls.push(call);
        }
    }
    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
    assert_eq!(people().await, before);
}

#[tokio::test]
async fn an_ended_login_says_so() {
    let server = SignInServer::start(Habits::default()).await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.sign_in_as(&server, "work", "office", "Garden");
    me.sign_in_to(&server, "home", "Garden");
    let app = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    let call = |login, text: &str| app.call(&Call::new(login, "search", text));
    assert!(call("office", "before").worked);
    assert!(!me.login("office").contains("Needs sign-in"));

    server.end_access("work").await;
    let ended = call("office", "ended");
    assert!(!ended.worked, "{ended:?}");
    for part in ["office", "sign in again", &proxy.dashboard()] {
        assert!(
            ended.text.to_lowercase().contains(part),
            "no {part:?} in {ended:?}"
        );
    }
    assert!(me.login("office").contains("Needs sign-in"));
    assert!(!me.login("home").contains("Needs sign-in"));
    let home = call("home", "meanwhile");
    assert!(home.worked, "{home:?}\n{}", proxy.logs());

    me.sign_in_again("office");
    me.pick_account("work");
    me.back_at_the_logins();
    assert!(!me.login("office").contains("Needs sign-in"));
    let again = call("office", "after");
    assert!(again.worked, "{again:?}\n{}", proxy.logs());
    let mut arrived = server.calls().await;
    arrived.retain(|call| call.account.is_some());
    let arrived: Vec<_> = arrived
        .into_iter()
        .map(|it| (it.account.unwrap(), it.text.unwrap()))
        .collect();
    let expected = [("work", "before"), ("home", "meanwhile"), ("work", "after")];
    assert_eq!(
        arrived,
        expected.map(|(account, text)| (account.into(), text.into()))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_elsewhere_cant_reach_my_computer() {
    let who = Who::Userinfo;
    let server = SignInServer::on_the_internet(Habits {
        who,
        ..Habits::default()
    })
    .await;
    let trap = Trap::set().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.sign_in_to(&server, "work", "Garden");
    let call = Call::new("work", "search", "invoice");
    let reply = Proxy::call_at(&url, &proxy.key_for(&url), &call).await;
    assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());

    let home = private_address();
    for address in [
        "https://localhost".to_owned(),
        "http://localhost".into(),
        "https://127.0.0.1".into(),
        "https://[::1]".into(),
        format!("https://{home}"),
        format!("http://{home}"),
    ] {
        let to = format!("{address}:{}/", trap.port);
        for lie in [
            json!({ "header": to }),
            json!({ "moved": to }),
            json!({ "resource": { "authorization_servers": [to] } }),
            json!({ "server": { "registration_endpoint": to } }),
            json!({ "server": { "authorization_endpoint": to } }),
            json!({ "server": { "token_endpoint": to } }),
            json!({ "server": { "userinfo_endpoint": to } }),
        ] {
            server.lie(lie.clone()).await;
            if me.try_to_sign_in(&server.url(), "home", "Garden").is_none() {
                assert!(me.text().contains("Test server"), "{lie}: {}", me.text());
                me.pick_account("home");
                me.error_instead_of_keep();
            }
            assert_eq!(trap.sprung(), 0, "{lie}");
        }
    }
    assert!(!me.logins().contains("home"));
    server.lie(json!({})).await;
    me.sign_in_to(&server, "home", "Garden");

    let _ = reqwest::get(format!("http://localhost:{}", trap.port)).await;
    let _ = reqwest::get(format!("http://{home}:{}", trap.port)).await;
    assert_eq!(trap.sprung(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_call_ever_uses_another_account() {
    let server = SignInServer::start(Habits::default()).await;
    let keys = TestServer::locked().await;
    let proxy = Arc::new(Proxy::start_empty().await);
    let mut me = Browser::first_visit(&proxy);
    let profiles = ["Garden", "Kitchen"].map(|name| (name, me.make_profile(name)));
    me.sign_in_to(&server, "work", "Garden");
    me.sign_in_to(&server, "home", "Garden");
    let error = me.add_key(&keys.url(), &key_of("work"), "keys", "Garden");
    assert_eq!(error, None);
    for login in ["work", "home", "keys"] {
        me.add_login("Kitchen", login);
        for (profile, _) in &profiles {
            me.turn_on(profile, login, "send");
        }
    }

    let (stop, stopped) = tokio::sync::watch::channel(false);
    let mut random = random();
    let answered = Answers::to_apps(4);
    let mut apps = JoinSet::new();
    for number in 0..4 {
        let (_, url) = profiles[number % 2].clone();
        let answered = answered.clone();
        let app = proxy.key_for(&url);
        let (stopped, mut random) = (stopped.clone(), random.fork());
        apps.spawn(async move {
            let mut answers = Vec::new();
            while !*stopped.borrow() || answers.len() < 125 {
                let mut together = JoinSet::new();
                for _ in 0..random.usize(1..6) {
                    let login = random.choice(["work", "home", "keys"]).unwrap();
                    let tool = random.choice(["send", "search"]).unwrap();
                    let text = format!("{number}-{:x}", random.u64(..));
                    let call = Call::new(login, tool, &text);
                    let (url, app) = (url.clone(), app.clone());
                    together.spawn(async move { (Proxy::call_at(&url, &app, &call).await, call) });
                }
                answers.extend(together.join_all().await);
                answered.count(number);
                let pause = Duration::from_millis(random.u64(0..100));
                tokio::time::sleep(pause).await;
            }
            answers
        });
    }

    let (_, url) = &profiles[0];
    let app = proxy.key_for(url);
    let mut renewed = Vec::new();
    let mut events = ["both know", "only the server knows", "switch", "again"].repeat(3);
    random.shuffle(&mut events);
    for event in events {
        println!("{event}");
        if event.contains("know") {
            for login in ["work", "home"] {
                let call = Call::new(login, "search", &format!("{:x}", random.u64(..)));
                renewed.push((Proxy::call_at(url, &app, &call).await, call));
            }
            answered.to_all_running_calls().await;
        }
        match event {
            "both know" => {
                server.wait(3601).await;
                proxy.wait(3601);
            }
            "only the server knows" => server.wait(3601).await,
            "switch" => {
                let (profile, _) = random.choice(&profiles).unwrap();
                let login = random.choice(["work", "home", "keys"]).unwrap();
                me.turn_off(profile, login, "send");
                me.turn_on(profile, login, "send");
            }
            _ => {
                let account = random.choice(["work", "home"]).unwrap();
                me.sign_in_again(account);
                me.pick_account(account);
                me.back_at_the_logins();
            }
        }
        let pause = Duration::from_millis(random.u64(100..1000));
        tokio::time::sleep(pause).await;
    }
    stop.send(true).unwrap();
    let by_apps = apps.join_all().await.into_iter().flatten();
    let answers: Vec<_> = by_apps.chain(renewed).collect();

    let (mut meant, mut off) = (Vec::new(), 0);
    for (reply, call) in answers {
        if reply.worked() {
            let account = if call.login == "keys" {
                "work"
            } else {
                &call.login
            };
            let verb = if call.tool == "send" { "sent" } else { "found" };
            let text = &reply.message["result"]["content"][0]["text"];
            assert_eq!(text, &format!("{account} {verb} {}", call.text));
            meant.push(call);
        } else {
            let switched = call.tool == "send" && reply.text.contains("switched off");
            assert!(switched, "{call:?}: {reply:?}\n{}", proxy.logs());
            off += 1;
        }
    }
    println!("{} calls worked, {off} were switched off", meant.len());
    assert!(meant.len() > 400 && server.renewals().await > 0);

    let mut arrived = server.calls().await;
    arrived.retain(|call| call.account.is_some());
    let (by_key, by_sign_in): (Vec<_>, Vec<_>) =
        meant.into_iter().partition(|call| call.login == "keys");
    assert_eq!(mistakes(&by_sign_in, &arrived), [""; 0]);
    let by_key: Vec<_> = by_key
        .into_iter()
        .map(|call| Call::new("work", &call.tool, &call.text))
        .collect();
    assert_eq!(mistakes(&by_key, &keys.calls().await), [""; 0]);
}

#[tokio::test]
async fn nothing_secret_is_left_lying_around() {
    let server = SignInServer::start(Habits::default()).await;
    let apps_register_themselves = false;
    let by_hand = SignInServer::start(Habits {
        apps_register_themselves,
        ..Habits::default()
    })
    .await;
    let keys = TestServer::locked().await;
    let mut proxy = Proxy::start_empty_on(postgres_of_its_own().await).await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let app = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    let before = proxy.sealed();

    me.sign_in_to(&server, "home", "Garden");
    let callback = me.callback_to_enter(&by_hand.url());
    let (id, secret) = by_hand.enter_app_by_hand(&callback).await;
    me.start_with_client(&id, &secret, "work", "Garden");
    me.pick_account("work");
    me.keep_login();
    let error = me.add_key(&keys.url(), "made-up-key-wrong", "keys", "Garden");
    assert!(error.is_some());
    let error = me.add_key(&keys.url(), &key_of("work"), "keys", "Garden");
    assert_eq!(error, None);

    let mut answers = String::new();
    let mut ask = async |time: &str, works: bool| {
        for login in ["home", "work", "keys"] {
            let outcome = app.call(&Call::new(login, "search", time));
            assert_eq!(outcome.worked, works, "{login} {time}: {outcome:?}");
            answers += &outcome.text;
        }
    };
    ask("at once", true).await;
    for server in [&server, &by_hand] {
        server.wait(3601).await;
    }
    proxy.wait(3601);
    ask("after an hour", true).await;
    proxy.restart().await;
    ask("after a restart", true).await;
    for server in [&server.mcp, &by_hand.mcp, &keys] {
        server.go_down();
    }
    ask("while they're down", false).await;
    for server in [&server.mcp, &by_hand.mcp, &keys] {
        server.come_back();
    }
    ask("when they're back", true).await;
    server.end_access("home").await;
    let ended = app.call(&Call::new("home", "search", "ended"));
    assert!(!ended.worked, "{ended:?}");
    answers += &ended.text;
    me.sign_in_again("home");
    me.pick_account("work");
    me.error();
    for page in ["/", "/logins"] {
        me.go(page);
        me.see("home");
    }

    let its_own = proxy.sealed().difference(&before).count();
    assert!(its_own >= 3, "the database holds no logins");
    let access = app.token();
    for (place, text, always_there) in [
        ("logs", proxy.logs(), "listening on"),
        ("pages", me.received(), "home"),
        ("answers", answers, "home"),
        ("database", proxy.stored(), "home"),
    ] {
        assert!(text.contains(always_there), "the {place}: {text}");
        assert_eq!(secrets_in(&text), [""; 0], "in the {place}");
        assert!(!text.contains(&access), "an app's access is in the {place}");
    }

    let all = proxy.sealed();
    for login in ["home", "work", "keys"] {
        me.delete_login(login);
    }
    let gone = all.difference(&proxy.sealed()).count();
    assert!(gone >= 3, "deleted logins left something behind");
    me.go("/");
    me.make_profile("made-up-key-planted");
    for text in [proxy.stored(), me.received()] {
        assert_ne!(secrets_in(&text), [""; 0]);
    }
}
