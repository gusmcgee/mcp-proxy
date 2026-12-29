//! The approved examples from docs/design.md. Changing one needs Gus's OK.

mod common;

use common::*;
use serde_json::json;
use std::sync::Arc;
use tokio::task::JoinSet;

/// I ask Claude Code for something from my work login and my home login.
/// The test server's record shows one call from each.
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

/// Several apps make hundreds of calls at once.
/// Every call arrives once, from the right login.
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
        // The answer names the account too, so it must have come back to whoever asked.
        let verb = if call.tool == "send" { "sent" } else { "found" };
        let expected = format!("{} {verb} {}", call.login, call.text);
        assert_eq!(
            reply.message["result"]["content"][0]["text"], expected,
            "{reply:?}"
        );
    }

    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

/// Someone plants a bug that mixes up the two logins.
/// The tests turn red, even though Claude Code says all went well.
#[tokio::test]
async fn a_mixup_is_noticed() {
    let server = TestServer::start(&["work", "home"]).await;
    // From outside, a mix-up in the code looks the same as each login holding the other one's key.
    let mixed_up = [
        Login {
            label: "work",
            account: "home",
        },
        Login {
            label: "home",
            account: "work",
        },
    ];
    let proxy = Proxy::start(&server, &mixed_up, &["work", "home"]).await;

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

/// I restart everything. Both logins still work.
#[tokio::test]
async fn logins_survive_a_restart() {
    let server = TestServer::start(&["work", "home"]).await;
    let mut proxy = Proxy::start(&server, &logins(&["work", "home"]), &["work", "home"]).await;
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

/// An app uses a wrong key, or none. It's refused, and nothing reaches the test server.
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
        // The right key with one letter changed.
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

/// An app calls a login that isn't in its profile. It's refused, and nothing reaches the test server.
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

/// I make a call that uses a login's key, then search the database and the logs for that key.
/// The call worked, and I find nothing.
#[tokio::test]
async fn login_keys_stay_secret() {
    let server = TestServer::start(&["work", "home"]).await;
    // The last login's key is wrong, because keys often get out in the message about a failure.
    let keys = [
        Login {
            label: "work",
            account: "work",
        },
        Login {
            label: "home",
            account: "home",
        },
        Login {
            label: "broken",
            account: "nobody",
        },
    ];
    let proxy = Proxy::start(&server, &keys, &["work", "home", "broken"]).await;
    let calls = [
        Call::new("work", "send", "hello"),
        Call::new("home", "send", "hello too"),
    ];
    for call in &calls {
        let reply = proxy.call(call).await;
        assert!(reply.worked(), "{reply:?}");
    }
    let failure = proxy
        .call(&Call::new("broken", "send", "never arrives"))
        .await;
    assert!(!failure.worked(), "{failure:?}");
    let refused = proxy
        .send(Some("Bearer made-up-key-wrong"), "tools/list", json!({}))
        .await;
    assert_eq!(refused.status, 401);

    // Everything is searched in one go, after making sure that there is something to search.
    let (stored, logs) = (proxy.stored(), proxy.logs());
    assert!(
        stored.contains("broken") && stored.contains(PROFILE),
        "{stored}"
    );
    assert!(logs.contains("listening on"), "{logs}");
    for (place, text) in [
        ("database", stored),
        ("logs", logs),
        ("answers", failure.text + &refused.text),
    ] {
        let found: Vec<_> = text
            .lines()
            .filter(|line| MARKERS.iter().any(|marker| line.contains(marker)))
            .collect();
        assert!(found.is_empty(), "a key is in the {place}: {found:?}");
    }
}

/// The first time I open it, it asks for a one-time code from the log and a new password.
/// The code works once.
#[tokio::test]
async fn the_first_visit_sets_the_password() {
    let mut proxy = Proxy::start_empty().await;
    let code = proxy.code();
    let mut me = Browser::open(&proxy);

    me.fill("One-time code", "a wrong code");
    me.fill("New password", PASSWORD);
    me.press("Set password");
    me.error();
    me.fill("One-time code", &code);
    me.press("Set password");
    me.see("Add server");

    // From now on the password opens it, and the code doesn't, also after a restart.
    for _ in 0..2 {
        let mut again = Browser::open(&proxy);
        again.fill("Password", PASSWORD);
        again.press("Sign in");
        again.see("Add server");

        let stolen = json!({ "code": code, "password": "made-up-password-8" });
        let reply = proxy.ask("POST", "/api/password", &stolen).await;
        assert_eq!(reply.status, 403, "{reply:?}");
        proxy.restart().await;
    }
    assert_eq!(proxy.code(), code, "it logged another code");
}

/// Someone without the password sees nothing and can change nothing.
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

    // What they see: the page, and a sign-in that an app has started.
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

    // What they can send without any page.
    let query = approval.split_once('?').unwrap().1;
    let new_server = json!({ "url": server.url(), "name": "theirs", "profile": "x" });
    for (method, path, body) in [
        ("GET", "/api/profiles", json!(null)),
        ("POST", "/api/profiles", json!({ "name": "Theirs" })),
        ("POST", "/api/servers", new_server),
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

/// I paste a server's URL, name it and pick a profile. Apps on that profile can use its tools.
#[tokio::test]
async fn a_server_is_added_by_its_url() {
    let (server, other) = (TestServer::open().await, TestServer::open().await);
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.make_profile("Kitchen");
    // The app is there first, so a server also reaches apps that are connected already.
    let app = App::signed_in(Kind::ClaudeCode, &url, &mut me).await;
    me.go("/");

    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    me.add_server(&other.url(), "recipes", "Kitchen");
    me.see_in("Kitchen", "recipes");
    assert!(!me.profile("Garden").contains("recipes"));

    let call = Call::new("notes", "send", "water the plants");
    let outcome = app.call(&call);
    assert!(outcome.worked, "{outcome:?}\n{}", proxy.logs());
    assert!(outcome.text.contains("open sent water the plants"));
    let elsewhere = app.call(&Call::new("recipes", "send", "wrong profile"));
    assert!(!elsewhere.worked, "{elsewhere:?}");

    let texts: Vec<_> = server
        .calls()
        .await
        .into_iter()
        .map(|call| call.text)
        .collect();
    assert_eq!(texts, [Some(call.text)]);
    assert_eq!(other.calls().await, []);
}

/// If the URL is wrong, needs a sign-in or is `localhost`, it isn't added, and the page says why.
#[tokio::test]
async fn a_server_that_cant_be_used_says_why() {
    let server = TestServer::open().await;
    let locked = TestServer::locked().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    me.make_profile("Garden");
    let before = server.record().await;

    let address = server.url().replace("http://", "").replace("/mcp", "");
    let (host, port) = address.split_once(':').unwrap();
    let mut urls: Vec<_> = ["localhost", "LOCALHOST", "notes.localhost", "localhost."]
        .into_iter()
        .chain(["127.0.0.1", "127.8.9.1", "2130706433", "0.0.0.0"])
        .chain(["[::1]", "[::]", "[::ffff:127.0.0.1]"])
        .map(|name| (format!("http://{name}:{port}/mcp"), "localhost"))
        .collect();
    urls.extend([
        (format!("http://{host}:1/mcp"), "can't be reached"),
        ("http://nowhere.invalid/mcp".into(), "can't be reached"),
        (
            proxy.dashboard().replace("localhost", host),
            "isn't an MCP server",
        ),
        (format!("http://{address}/record"), "isn't an MCP server"),
        (locked.url(), "needs a sign-in"),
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
    assert!(asked <= 2, "a localhost address was used");

    // The same form works for one that can be used.
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
}

/// I add a profile's URL to Claude Code or Codex.
/// My browser opens, I approve, and it works, with no key to copy.
#[tokio::test]
async fn an_app_signs_in_through_the_browser() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");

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

/// After an hour or a restart, the app still works without signing in again.
#[tokio::test]
async fn an_app_stays_signed_in() {
    let server = TestServer::open().await;
    let mut proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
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

/// If an app tries a profile I didn't approve it for, it's refused, and nothing reaches the server.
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

/// When I remove an app, its next call is refused. My other apps keep working.
#[tokio::test]
async fn a_removed_app_is_cut_off() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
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

/// Only the app that made the call asks me. It says which login, and it runs only after I approve.
#[tokio::test]
async fn a_prompt_waits_for_my_answer() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
    // Another app is connected the whole time.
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
    assert_eq!(other.prompts(), [""; 0]);
}

/// If I decline or never answer, nothing happens on the server.
#[tokio::test]
async fn a_declined_prompt_does_nothing() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");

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

    // Another app's yes only counts for its own call.
    let app = App::signed_in(Kind::Codex, &url, &mut me).await;
    let call = app.begin(&Call::new("notes", "delete", "approved"));
    app.prompt().await;
    app.answer("accept");
    assert!(call.outcome().worked, "{}", proxy.logs());
    assert_eq!(server.deleted().await, ["approved"]);
}

/// I approve Claude Code twice, as "laptop" and "desk".
/// The dashboard shows both names, and removing one leaves the other working.
#[tokio::test]
async fn an_app_has_the_name_i_gave_it() {
    let server = TestServer::open().await;
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    let url = me.make_profile("Garden");
    me.add_server(&server.url(), "notes", "Garden");
    me.see_in("Garden", "notes");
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

/// I open the page of another program on my computer while I'm signed in to the dashboard.
/// Nothing that my browser sends it there opens the dashboard.
#[tokio::test(flavor = "multi_thread")]
async fn other_local_pages_cant_use_the_dashboard() {
    let proxy = Proxy::start_empty().await;
    let mut me = Browser::first_visit(&proxy);
    me.make_profile("Garden");
    let program = OtherProgram::start(&proxy).await;

    // Its page can't use the dashboard through my browser.
    me.go(&program.url);
    me.see(TRIED);
    let text = me.text();
    assert!(!text.contains("Garden"), "it can read my profiles:\n{text}");

    // The program itself can't either, with everything that my browser sent it.
    let heard = program.heard();
    assert!(!heard.is_empty());
    for headers in heard {
        let list = proxy.ask_with(headers.clone(), "GET", "/api/profiles", &json!(null));
        let list = list.await;
        assert_eq!(list.status, 401, "{headers:?} opens it: {list:?}");
    }

    // I was signed in all along.
    me.go("/");
    me.see_in("Garden", "/p/");
    assert!(!me.text().contains("Theirs"));
}
