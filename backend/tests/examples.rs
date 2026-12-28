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
