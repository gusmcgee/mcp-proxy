use crate::common;

use common::{old_app::OldApp, *};
use reqwest::Method;
use serde_json::{Value, json};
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
    let before = server.calls().await;
    let reply = Proxy::list_tools(&url, &token).await;
    assert_eq!(reply.status, 401, "{reply:?}");
    let refused = removed.call(&Call::new("notes", "send", "after"));
    assert!(!refused.worked, "{refused:?}");
    assert_eq!(server.calls().await, before);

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

fn result_text(answer: &Value) -> &str {
    answer["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("not a result: {answer}"))
}

fn why_it_failed(answer: &Value) -> &str {
    answer["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("not an error: {answer}"))
}

async fn the_proxy_looks_at_the_clock() {
    tokio::time::sleep(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn an_old_server_can_be_added() {
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let key = proxy.key_for(&url);
    for (login, turns_down_the_new_version) in [
        ("refuses", "refuses"),
        ("silent", "says nothing"),
        ("empty", "answers empty"),
    ] {
        let server = TestServer::old_that(turns_down_the_new_version).await;
        me.go("/");
        me.add_server(&server.url(), login, "Garden");
        me.see_in("Garden", login);

        let tools = Proxy::tools_of(&url, &key).await;
        assert!(tools.contains(&format!("{login}__search")), "{tools:?}");
        let (new, old) = (format!("{login} new"), format!("{login} old"));
        let reply = Proxy::call_at(&url, &key, &Call::new(login, "search", &new)).await;
        assert!(reply.worked(), "{reply:?}");
        let app = OldApp::open_at(&url, &key).await;
        let (worked, reply) = app.try_call(&Call::new(login, "search", &old)).await;
        assert!(worked, "{reply}");
        assert_eq!(server.did().await, [new, old]);
    }
}

#[tokio::test]
async fn old_and_new_servers_share_a_profile() {
    let new = TestServer::open().await;
    let old = TestServer::old_that("refuses").await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&new.url(), "recent", "Garden");
    me.see_in("Garden", "recent");
    let key = proxy.key_for(&url);
    let authorization = format!("Bearer {key}");
    let discover = async || {
        let headers = [("authorization", &*authorization)];
        let reply = Proxy::send_to(&url, &headers, "server/discover", json!({})).await;
        reply.message
    };
    let an_open_app_calls = async |text: &str| {
        let reply = Proxy::call_at(&url, &key, &Call::new("recent", "search", text)).await;
        assert!(reply.worked(), "{reply:?}");
    };
    assert!(discover().await["result"].is_object());
    an_open_app_calls("before").await;

    me.add_server(&old.url(), "former", "Garden");
    me.see_in("Garden", "former");
    an_open_app_calls("after").await;
    let method_not_found = -32601;
    let answer = discover().await;
    assert_eq!(answer["error"]["code"], method_not_found, "{answer}");

    let app = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    for login in ["recent", "former"] {
        let outcome = app.call(&Call::new(login, "search", "opened later"));
        assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
    }
    assert_eq!(new.did().await, ["before", "after", "opened later"]);
    assert_eq!(old.did().await, ["opened later"]);
}

#[tokio::test]
async fn an_old_servers_question_reaches_me() {
    let server = TestServer::old_that("refuses").await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");

    let (names_its_call, names_no_call) = (("delete", "Delete"), ("remove", "Remove"));
    let mut approved = Vec::new();
    for kind in [Kind::ClaudeCode, Kind::Codex] {
        let app = App::signed_in(kind, &url, &mut me).await;
        for (tool, asks) in [names_no_call, names_its_call] {
            let text = format!("{tool} by {}", app.name());
            for answer in ["decline", "accept"] {
                let mut call = app.begin(&Call::new("notes", tool, &text));
                let question = app.prompt_of(&mut call).await;
                assert_eq!(question, format!("[notes] {asks} {text}?"));
                assert!(call.waits());
                assert_eq!(server.deleted().await, approved, "it didn't wait");

                app.answer(answer);
                let outcome = call.outcome();
                if answer == "accept" {
                    assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
                    approved.push(text.clone());
                }
                assert_eq!(server.deleted().await, approved, "{answer}: {outcome:?}");
                app.forget_prompts();
            }
        }
        let mut call = app.begin(&Call::new("notes", "remove", "never answered"));
        app.prompt_of(&mut call).await;
        app.leave(call);
    }
    assert_eq!(server.deleted().await, approved);
}

#[tokio::test]
async fn two_apps_never_get_each_others_questions() {
    let server = TestServer::old_that("refuses").await;
    let setup = json!({
        "logins": [{ "label": "notes", "url": server.url(), "key": "" }],
        "profiles": [{ "id": PROFILE, "logins": ["notes"], "key": APP_KEY }],
    });
    let proxy = Proxy::start_with(&setup).await;
    let another_app = proxy.key_for(&proxy.url());
    let windows = [
        OldApp::open(&proxy, APP_KEY).await,
        OldApp::open(&proxy, APP_KEY).await,
        OldApp::open(&proxy, &another_app).await,
    ];

    let mut random = random();
    let mut approved = Vec::new();
    for round in 0..8 {
        let texts = [0, 1, 2].map(|window| format!("{round} in window {window}"));
        let tool = random.choice(["remove", "delete"]).unwrap();
        let calls = [0, 1, 2].map(|window| Call::new("notes", tool, &texts[window]));
        let (mut first, mut second, mut third) = tokio::join!(
            windows[0].begin(&calls[0]),
            windows[1].begin(&calls[1]),
            windows[2].begin(&calls[2]),
        );
        let (one, two, three) = tokio::join!(first.question(), second.question(), third.question());
        let verb = if tool == "remove" { "Remove" } else { "Delete" };
        for (question, text) in [&one, &two, &three].into_iter().zip(&texts) {
            let message = &question["params"]["message"];
            assert_eq!(*message, format!("[notes] {verb} {text}?"));
        }

        let mut waiting = [(first, one), (second, two), (third, three)]
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();
        random.shuffle(&mut waiting);
        for (window, (mut call, question)) in waiting {
            let says = random.choice(["accept", "decline"]).unwrap();
            windows[window].answer(&question, says).await;
            let answer = call.end().await;
            assert!(result_text(&answer).ends_with(&*texts[window]), "{answer}");
            if says == "accept" {
                approved.push(texts[window].clone());
            }
            assert_eq!(server.deleted().await, approved);
        }
    }
    assert!(!approved.is_empty());

    let _older_call = windows[0].begin(&Call::new("notes", "work", "older")).await;
    server.works_on(&["older"]).await;
    let mut call = windows[1]
        .begin(&Call::new("notes", "remove", "newer"))
        .await;
    let question = call.question().await;
    assert_eq!(question["params"]["message"], "[notes] Remove newer?");
}

#[tokio::test]
async fn a_stopped_call_stops_at_the_server() {
    for server in [
        TestServer::open_and_working().await,
        TestServer::old_that("refuses").await,
    ] {
        let setup = json!({
            "logins": [{ "label": "notes", "url": server.url(), "key": "" }],
            "profiles": [{ "id": PROFILE, "logins": ["notes"], "key": APP_KEY }],
        });
        let proxy = Proxy::start_with(&setup).await;
        let work = |text: &str| Call::new("notes", "work", text);
        let app = OldApp::open(&proxy, APP_KEY).await;
        let mut first = app.begin(&work("first")).await;
        let stopped = app.begin(&work("stopped")).await;
        let mut last = app.begin(&work("last")).await;
        let (url, call) = (proxy.url(), work("stopped by a new app"));
        let in_a_new_app = tokio::spawn(async move { Proxy::call_at(&url, APP_KEY, &call).await });
        let all = ["first", "stopped", "last", "stopped by a new app"];
        server.works_on(&all).await;

        app.cancel(&stopped).await;
        let told = async |texts: &[&str]| {
            wait_for("The server hears it", async || {
                (server.told_to_stop().await == texts).then_some(())
            })
            .await;
        };
        told(&["stopped"]).await;
        in_a_new_app.abort();
        told(&["stopped", "stopped by a new app"]).await;

        for (text, call) in [("last", &mut last), ("first", &mut first)] {
            server.finish(text).await;
            let answer = call.end().await;
            assert_eq!(result_text(&answer), format!("open finished {text}"));
        }
        assert_eq!(server.told_to_stop().await.len(), 2);
    }
}

#[tokio::test]
async fn a_long_call_can_take_its_time() {
    for server in [
        TestServer::open_and_working().await,
        TestServer::old_that("refuses").await,
    ] {
        let setup = json!({
            "logins": [{ "label": "notes", "url": server.url(), "key": "" }],
            "profiles": [{ "id": PROFILE, "logins": ["notes"], "key": APP_KEY }],
        });
        let proxy = Proxy::start_with(&setup).await;
        let app = OldApp::open(&proxy, APP_KEY).await;
        let mut call = app
            .begin_with_progress(&Call::new("notes", "work", "a long one"))
            .await;
        server.works_on(&["a long one"]).await;

        for step in 1..=6 {
            server.report("a long one", step).await;
            let heard = call.hear().await;
            assert_eq!(heard["method"], "notifications/progress", "{heard}");
            assert_eq!(heard["params"]["progressToken"], "a long one", "{heard}");
            assert_eq!(heard["params"]["progress"].as_f64(), Some(step.into()));
            proxy.be_silent_for(100);
        }
        the_proxy_looks_at_the_clock().await;
        server.finish("a long one").await;
        let answer = call.end().await;
        assert_eq!(result_text(&answer), "open finished a long one");
    }
}

#[tokio::test]
async fn a_silent_call_ends() {
    let server = TestServer::open_and_working().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    let app = OldApp::with_forms_at(&url, &proxy.key_for(&url)).await;

    let mut asks = app
        .begin(&Call::new("notes", "delete", "answered late"))
        .await;
    let question = asks.question().await;
    proxy.be_silent_for(600);
    the_proxy_looks_at_the_clock().await;
    app.answer(&question, "accept").await;
    assert_eq!(result_text(&asks.end().await), "open deleted answered late");

    let mut silent = app.begin(&Call::new("notes", "work", "silent")).await;
    server.works_on(&["silent"]).await;
    me.go("about:blank");
    let lists = server.lists_asked_for().await;
    proxy.be_silent_for(241);
    let answer = silent.end().await;
    let why = why_it_failed(&answer);
    assert!(
        why.contains("notes") && why.contains("isn't known"),
        "{why}"
    );

    wait_for("The look at the server", async || {
        (server.lists_asked_for().await > lists).then_some(())
    })
    .await;
    assert!(!me.login("notes").contains("Can't reach"));
    let (worked, reply) = app.try_call(&Call::new("notes", "search", "after")).await;
    assert!(worked, "{reply}");
    let calls = server.calls().await.into_iter();
    let silent = calls.filter(|call| call.text.as_deref() == Some("silent"));
    assert_eq!(silent.count(), 1);
}

#[tokio::test]
async fn a_restart_lets_calls_finish() {
    let elsewhere = TestServer::old_that("refuses").await;
    let here = TestServer::open_and_working_on_this_computer().await;
    let setup = json!({
        "logins": [
            { "label": "elsewhere", "url": elsewhere.url(), "key": "" },
            { "label": "here", "url": here.url(), "key": "" },
        ],
        "profiles": [{ "id": PROFILE, "logins": ["elsewhere", "here"], "key": APP_KEY }],
    });
    let mut proxy = Proxy::start_with(&setup).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut short = app.begin(&Call::new("elsewhere", "work", "short")).await;
    let mut short_here = app.begin(&Call::new("here", "work", "short here")).await;
    let mut long = app.begin(&Call::new("elsewhere", "work", "long")).await;
    elsewhere.works_on(&["short", "long"]).await;
    here.works_on(&["short here"]).await;

    let calls = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        elsewhere.finish("short").await;
        here.finish("short here").await;
        assert_eq!(result_text(&short.end().await), "open finished short");
        let answer = short_here.end().await;
        assert_eq!(result_text(&answer), "open finished short here");
        let answer = long.end().await;
        let why = why_it_failed(&answer);
        assert!(
            why.contains("elsewhere") && why.contains("isn't known"),
            "{why}"
        );
    };
    let (took, ()) = tokio::join!(proxy.stop_like_docker(), calls);
    assert!(
        took < Duration::from_secs(10),
        "Docker would have killed it"
    );
    assert_eq!(elsewhere.told_to_stop().await, ["long"]);

    proxy.start_all_again().await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let (worked, reply) = app.try_call(&Call::new("here", "search", "after")).await;
    assert!(worked, "{reply}");
    let _listens = app.send(Method::GET, None).await;
    let took = proxy.stop_like_docker().await;
    assert!(
        took < Duration::from_secs(2),
        "nothing ran, but it took {took:?}"
    );
}

#[tokio::test]
async fn an_answer_over_the_limit_ends_only_its_call() {
    for server in [
        TestServer::open_and_working().await,
        TestServer::old_that("refuses").await,
    ] {
        let setup = json!({
            "logins": [{ "label": "notes", "url": server.url(), "key": "" }],
            "profiles": [{ "id": PROFILE, "logins": ["notes"], "key": APP_KEY }],
        });
        let proxy = Proxy::start_with(&setup).await;
        let app = OldApp::open(&proxy, APP_KEY).await;
        let mut meanwhile = app.begin(&Call::new("notes", "work", "meanwhile")).await;
        server.works_on(&["meanwhile"]).await;

        let (fits, too_large) = ("16000000", "17000000");
        let answer = app.call(&Call::new("notes", "large", fits)).await;
        assert_eq!(result_text(&answer).len(), 16_000_000);
        let answer = app.call(&Call::new("notes", "large", too_large)).await;
        assert!(answer["result"].is_null(), "17 MB came through");
        let why = why_it_failed(&answer);
        assert!(why.contains("notes") && why.contains("16 MB"), "{why}");

        server.finish("meanwhile").await;
        let answer = meanwhile.end().await;
        assert_eq!(result_text(&answer), "open finished meanwhile");
        assert_eq!(server.did().await, ["meanwhile", fits, too_large]);
    }
}

#[tokio::test]
async fn a_server_that_falls_asleep_comes_back() {
    let sleeps = TestServer::open_and_working().await;
    let stays_awake = TestServer::open_and_working().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    for (server, login) in [(&sleeps, "asleep"), (&stays_awake, "awake")] {
        me.add_server(&server.url(), login, "Garden");
        me.see_in("Garden", login);
    }
    let app = OldApp::open_at(&url, &proxy.key_for(&url)).await;
    let mut call = app.begin(&Call::new("asleep", "work", "goodnight")).await;
    sleeps.works_on(&["goodnight"]).await;

    sleeps.stop_answering().await;
    proxy.be_silent_for(241);
    let answer = call.end().await;
    let why = why_it_failed(&answer);
    assert!(
        why.contains("asleep") && why.contains("isn't known"),
        "{why}"
    );
    wait_for("The problem", async || {
        me.login("asleep").contains("Can't reach").then_some(())
    })
    .await;
    assert!(!me.login("awake").contains("Can't reach"));
    let (worked, reply) = app
        .try_call(&Call::new("awake", "search", "meanwhile"))
        .await;
    assert!(worked, "{reply}");

    sleeps.answer_again().await;
    proxy.wait(61);
    wait_for("The end of the problem", async || {
        (!me.login("asleep").contains("Can't reach")).then_some(())
    })
    .await;
    let (worked, reply) = app
        .try_call(&Call::new("asleep", "search", "morning"))
        .await;
    assert!(worked, "{reply}");
    assert_eq!(sleeps.did().await, ["goodnight", "morning"]);
}

fn state_of(switches: &[(String, bool)], tool: &str) -> Option<bool> {
    let found = switches.iter().find(|(name, _)| name == tool);
    found.map(|(_, on)| *on)
}

#[tokio::test]
async fn a_renamed_account_asks_me() {
    let server = SignInServer::start(Habits::default()).await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.sign_in_to(&server, "work", "Garden");
    me.turn_off("Garden", "work", "send");
    let app = proxy.key_for(&url);
    let call = async |text: &str| {
        let call = Call::new("work", "search", text);
        let reply = Proxy::call_at(&url, &app, &call).await;
        assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());
        call
    };
    server.name_accounts_anew().await;

    let mut calls = Vec::new();
    for answer in ["leave", "keep"] {
        me.sign_in_again("work");
        me.pick_account("work");
        assert_eq!(me.error_instead_of_keep(), None);
        assert!(me.text().contains("work@example.com"), "{}", me.text());
        if answer == "leave" {
            me.leave_it_as_it_was();
        } else {
            me.keep_login();
        }
        assert!(me.login("work").contains("work@example.com"));
        calls.push(call(answer).await);
        assert_eq!(
            state_of(&me.switches("Garden", "work"), "send"),
            Some(false)
        );
    }

    me.sign_in_again("work");
    me.pick_account("home");
    let error = me.error();
    assert!(error.contains("home@example.com"), "{error}");
    calls.push(call("after another account").await);
    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn a_logins_permissions_can_change() {
    let server = SignInServer::start(Habits {
        apps_register_themselves: false,
        scope_for_send: Some("write"),
        ..Habits::default()
    })
    .await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let callback = me.callback_to_enter(&server.url());
    let (id, secret) = server.enter_app_by_hand(&callback).await;
    me.fill("Permissions", "read write");
    me.start_with_client(&id, &secret, "work", "Garden");
    me.pick_account("work");
    me.keep_login();
    me.turn_off("Garden", "work", "send");

    server.lie(json!({ "refusedScope": "write" })).await;
    me.start_to_sign_in_again("work");
    let error = me.error();
    assert!(error.contains("permission"), "{error}");

    me.change_permissions("work", "read");
    me.pick_account("work");
    me.back_at_the_logins();
    assert!(me.login("work").contains("work@example.com"));
    assert_eq!(
        state_of(&me.switches("Garden", "work"), "send"),
        Some(false)
    );
    let app = proxy.key_for(&url);
    let call = Call::new("work", "search", "invoice");
    let reply = Proxy::call_at(&url, &app, &call).await;
    assert!(reply.worked(), "{reply:?}\n{}", proxy.logs());
    assert_eq!(mistakes(&[call], &server.calls().await), [""; 0]);

    me.start_to_sign_in_again("work");
    me.pick_account("work");
    me.back_at_the_logins();
}

#[tokio::test]
async fn a_shared_client_id_is_corrected_once() {
    let server = SignInServer::start(Habits {
        apps_register_themselves: false,
        ..Habits::default()
    })
    .await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let callback = me.callback_to_enter(&server.url());
    let (id, secret) = server.enter_app_by_hand(&callback).await;
    me.start_with_client(&id, &secret, "work", "Garden");
    me.pick_account("work");
    me.keep_login();
    me.sign_in_to(&server, "home", "Garden");
    let app = proxy.key_for(&url);
    let call = async |login: &str, text: &str| {
        Proxy::call_at(&url, &app, &Call::new(login, "search", text)).await
    };
    let an_hour_later = async || {
        server.wait(3601).await;
        proxy.wait(3601);
    };

    let corrected = server.change_client_secret(&id).await;
    an_hour_later().await;
    for login in ["work", "home"] {
        let reply = call(login, "with the old secret").await;
        assert!(!reply.worked(), "{reply:?}");
        assert!(me.login(login).contains("Client ID rejected"));
    }
    me.change_client("work", &id, &corrected);
    me.pick_account("work");
    me.back_at_the_logins();
    for login in ["work", "home"] {
        let reply = call(login, "with the new secret").await;
        assert!(reply.worked(), "{login}: {reply:?}\n{}", proxy.logs());
        assert!(!me.login(login).contains("Client ID rejected"));
    }

    let (another, secret) = server.enter_app("another-by-hand", &callback).await;
    me.change_client("work", &another, &secret);
    me.pick_account("work");
    me.back_at_the_logins();
    an_hour_later().await;
    for login in ["work", "home"] {
        let reply = call(login, "with two client IDs").await;
        assert!(reply.worked(), "{login}: {reply:?}\n{}", proxy.logs());
    }
}

#[tokio::test]
async fn a_login_refused_for_a_moment_comes_back() {
    let server = TestServer::locked().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let error = me.add_key(&server.url(), &key_of("work"), "mail", "Garden");
    assert_eq!(error, None);
    let app = proxy.key_for(&url);
    let call =
        async |text: &str| Proxy::call_at(&url, &app, &Call::new("mail", "search", text)).await;

    server.refuse(&["tools/list"]).await;
    proxy.wait(61);
    wait_for("The problem", async || {
        me.login("mail").contains("Needs sign-in").then_some(())
    })
    .await;
    assert!(me.login("mail").contains("The server refused its key."));
    server.refuse(&[]).await;
    proxy.wait(61);
    wait_for("The end of the problem", async || {
        (!me.login("mail").contains("Needs sign-in")).then_some(())
    })
    .await;
    assert_eq!(server.calls().await.len(), 0);

    server.refuse(&["tools/call"]).await;
    assert!(!call("refused").await.worked());
    for _the_first_is_saved_before_the_second_starts in 0..2 {
        let lists = server.lists_asked_for().await;
        proxy.wait(61);
        wait_for("A list that works", async || {
            me.go("/logins");
            (server.lists_asked_for().await > lists).then_some(())
        })
        .await;
    }
    assert!(me.login("mail").contains("Needs sign-in"));
    server.refuse(&[]).await;
    let reply = call("works again").await;
    assert!(reply.worked(), "{reply:?}");
    assert!(!me.login("mail").contains("Needs sign-in"));
}

const NOT_DONE: &str = "Not done";
const NOT_KNOWN: &str = "Not known";

#[tokio::test]
async fn a_failed_call_is_on_the_dashboard() {
    let works = TestServer::open_and_working().await;
    let goes_down = TestServer::open_and_working().await;
    let talks_nonsense = TestServer::open_and_working().await;
    let needs_more = SignInServer::start(Habits {
        scope_for_send: Some("write"),
        ..Habits::default()
    })
    .await;
    let proxy = Proxy::start_empty().await;
    let session = proxy.signed_in().await;
    let mut me = Browser::signed_in(&proxy);
    let url = me.make_profile("Garden");
    for (server, login) in [
        (&works, "silent"),
        (&works, "blind"),
        (&works, "ignored"),
        (&goes_down, "broken"),
        (&goes_down, "down"),
        (&talks_nonsense, "nonsense"),
    ] {
        me.add_server(&server.url(), login, "Garden");
        me.see_in("Garden", login);
    }
    me.sign_in_as(&needs_more, "work", "limited", "Garden");
    let (_, access) = SmallApp::signed_in(&proxy, &session, "Laptop", &url).await;
    let app = OldApp::with_forms_at(&url, &access.access).await;
    let shows_no_forms = OldApp::open_at(&url, &access.access).await;

    let mut silent = app.begin(&Call::new("silent", "work", "silent")).await;
    works.works_on(&["silent"]).await;
    proxy.be_silent_for(241);
    why_it_failed(&silent.end().await);

    let mut broken = app.begin(&Call::new("broken", "work", "broken")).await;
    goes_down.works_on(&["broken"]).await;
    goes_down.go_down();
    why_it_failed(&broken.end().await);
    let down = Call::new("down", "search", "down");
    assert!(!app.try_call(&down).await.0);

    talks_nonsense.answer_calls_with("<h1>Hello</h1>").await;
    assert!(
        !app.try_call(&Call::new("nonsense", "search", "nonsense"))
            .await
            .0
    );
    assert!(
        !app.try_call(&Call::new("limited", "send", "limited"))
            .await
            .0
    );
    assert!(
        !shows_no_forms
            .try_call(&Call::new("blind", "delete", "blind"))
            .await
            .0
    );
    let mut ignored = app.begin(&Call::new("ignored", "delete", "ignored")).await;
    let question = ignored.question().await;
    app.answer_with_an_error(&question).await;
    why_it_failed(&ignored.end().await);

    me.go("/");
    wait_for("The sign for all of them", async || {
        (me.in_the_menu("Activity") == "Activity 7 with a problem").then_some(())
    })
    .await;
    let shown = me.calls_with_a_problem();
    let newest_first = [
        ("ignored", "delete", NOT_DONE),
        ("blind", "delete", NOT_DONE),
        ("limited", "send", NOT_DONE),
        ("nonsense", "search", NOT_KNOWN),
        ("down", "search", NOT_DONE),
        ("broken", "work", NOT_KNOWN),
        ("silent", "work", NOT_KNOWN),
    ];
    assert_eq!(shown.len(), newest_first.len(), "{shown:#?}");
    for (row, (login, tool, word)) in shown.iter().zip(newest_first) {
        let between_hours_and_minutes = ":";
        for part in [
            login,
            tool,
            word,
            "Laptop",
            "Garden",
            between_hours_and_minutes,
        ] {
            assert!(row.contains(part), "{login} without {part:?}: {row}");
        }
    }
    goes_down.come_back();
    let mut done = works.deleted().await;
    for server in [&works, &goes_down, &talks_nonsense, &needs_more.mcp] {
        done.extend(server.did().await);
    }
    assert_eq!(done, ["silent", "broken"]);

    me.go("/");
    assert_eq!(me.in_the_menu("Activity"), "Activity");
    goes_down.go_down();
    assert!(!app.try_call(&down).await.0);
    wait_for("The sign on a page that is open", async || {
        (me.in_the_menu("Activity") == "Activity 1 with a problem").then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_call_lost_in_a_restart_is_on_the_dashboard() {
    let server = TestServer::open_and_working().await;
    let mut proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    let key = proxy.key_for(&url);
    for login in ["stopped", "killed"] {
        me.add_server(&server.url(), login, "Garden");
        me.see_in("Garden", login);
        let app = OldApp::open_at(&url, &key).await;
        let _call = app.begin(&Call::new(login, "work", login)).await;
        server.works_on(&[login]).await;
        if login == "stopped" {
            proxy.stop_like_docker().await;
            proxy.start_all_again().await;
        } else {
            let time_to_save_it = Duration::from_secs(1);
            tokio::time::sleep(time_to_save_it).await;
            proxy.kill_and_start_again().await;
        }
        me.go("/");
        me.see_in("Garden", login);
    }

    let shown = me.calls_with_a_problem();
    assert_eq!(shown.len(), 2, "{shown:#?}");
    for (row, login) in shown.iter().zip(["killed", "stopped"]) {
        assert!(row.contains(login) && row.contains(NOT_KNOWN), "{row}");
    }
}

#[tokio::test]
async fn ordinary_calls_arent_problems() {
    let server = TestServer::open_and_working().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    let app = OldApp::with_forms_at(&url, &proxy.key_for(&url)).await;

    let (worked, reply) = app.try_call(&Call::new("notes", "search", "works")).await;
    assert!(worked, "{reply}");
    let mut fails = app.begin(&Call::new("notes", "work", "fails")).await;
    server.works_on(&["fails"]).await;
    server.fail("fails").await;
    assert_eq!(result_text(&fails.end().await), "open failed at fails");
    let stopped = app.begin(&Call::new("notes", "work", "stopped")).await;
    server.works_on(&["stopped"]).await;
    app.cancel(&stopped).await;
    wait_for("The end of the call", async || {
        (!server.told_to_stop().await.is_empty()).then_some(())
    })
    .await;
    let mut declined = app.begin(&Call::new("notes", "delete", "declined")).await;
    let question = declined.question().await;
    app.answer(&question, "decline").await;
    assert_eq!(result_text(&declined.end().await), "open kept declined");

    me.go("/");
    assert_eq!(me.in_the_menu("Activity"), "Activity");
    assert_eq!(me.calls_with_a_problem(), [""; 0]);
    let shown = me.all_calls();
    let newest_first = [
        ("delete", "Error from the tool"),
        ("work", "Stopped"),
        ("work", "Error from the tool"),
        ("search", "Worked"),
    ];
    assert_eq!(shown.len(), newest_first.len(), "{shown:#?}");
    for (row, (tool, word)) in shown.iter().zip(newest_first) {
        assert!(row.contains(tool) && row.contains(word), "{row}");
    }
}
