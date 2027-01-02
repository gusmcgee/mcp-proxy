use crate::common;

use common::*;
use futures_util::future::join_all;
use serde_json::{Value, json};

struct Dashboard {
    proxy: Proxy,
    me: Session,
}

impl Dashboard {
    async fn start() -> Self {
        let profiles = json!([
            { "id": PROFILE, "logins": [], "key": APP_KEY },
            { "id": "another1", "logins": [], "key": OTHER_APP_KEY },
        ]);
        let proxy = Proxy::start_with(&json!({ "logins": [], "profiles": profiles })).await;
        let me = proxy.signed_in().await;
        Self { proxy, me }
    }

    async fn add(&self, url: &str, name: &str, more: Value) -> Reply {
        let mut new = json!({ "url": url, "name": name, "note": "", "profiles": [PROFILE] });
        for (field, value) in more.as_object().unwrap() {
            new[field] = value.clone();
        }
        self.me.api("POST", "/api/logins", &new).await
    }

    async fn added(&self, url: &str, name: &str, more: Value) -> Value {
        let reply = self.add(url, name, more).await;
        assert_eq!(reply.status, 201, "{name}: {reply:?}");
        reply.message
    }

    async fn check(&self, url: &str) -> Reply {
        let body = json!({ "url": url });
        self.me.api("POST", "/api/logins/check", &body).await
    }

    async fn change(&self, login: &Value, change: Value) -> Reply {
        let path = format!("/api/logins/{}", login["id"]);
        self.me.api("PATCH", &path, &change).await
    }

    async fn delete(&self, login: &Value) -> Reply {
        let path = format!("/api/logins/{}", login["id"]);
        self.me.api("DELETE", &path, &Value::Null).await
    }

    async fn logins(&self) -> Value {
        self.me
            .api("GET", "/api/logins", &Value::Null)
            .await
            .message
    }

    async fn search(&self, login: &str, text: &str) -> Reply {
        self.proxy.call(&Call::new(login, "search", text)).await
    }

    fn other_profile(&self) -> String {
        self.proxy.url().replace(PROFILE, "another1")
    }

    async fn tools_of_the_other_profile(&self) -> Vec<String> {
        Proxy::tools_of(&self.other_profile(), OTHER_APP_KEY).await
    }
}

fn assert_refused(reply: &Reply, why: &str) {
    assert_eq!(reply.status, 422, "{why}: {reply:?}");
    let error = reply.message["error"].as_str().unwrap();
    assert!(error.contains(why), "{error:?} doesn't say {why:?}");
    assert!(error.ends_with('.'), "{error}");
    assert_eq!(secrets_in(error), [""; 0]);
}

async fn who_called(server: &TestServer) -> Vec<Option<String>> {
    let calls = server.calls().await.into_iter();
    calls.map(|call| call.account).collect()
}

#[tokio::test]
async fn a_new_login_works_in_its_profiles_and_shows_no_key() {
    let server = TestServer::locked().await;
    let it = Dashboard::start().await;
    let url = format!("{}?api_key={}", server.url(), key_of("query"));
    let new = json!({
        "note": " For work ",
        "profiles": [PROFILE, "another1", PROFILE],
        "key": format!(" {}\n", key_of("work")),
    });
    let login = it.added(&url, "mail", new).await;
    let tools = login["tools"].as_array().unwrap();
    let shown: Vec<_> = tools.iter().map(|tool| &tool["name"]).collect();
    let names = ["delete", "delete_all", "search", "send", "visit"];
    assert_eq!(shown, names);
    let expected = json!({
        "id": login["id"],
        "name": "mail",
        "server": server.url().replace("/mcp", ""),
        "kind": "key",
        "account": null,
        "own_client": false,
        "permissions": [],
        "note": "For work",
        "problem": null,
        "reason": null,
        "tools": tools,
        "tools_from": login["tools_from"],
    });
    assert_eq!(login, expected);
    assert_eq!(it.logins().await, json!([expected]));

    let offered = names.map(|name| format!("mail__{name}"));
    assert_eq!(it.proxy.tools().await, offered);
    assert_eq!(it.tools_of_the_other_profile().await, offered);
    let works = it.search("mail", "invoice").await;
    assert!(works.worked(), "{works:?}");
    let other = it.other_profile();
    let works = Proxy::call_at(&other, OTHER_APP_KEY, &Call::new("mail", "search", "too")).await;
    assert!(works.worked(), "{works:?}");
    assert_eq!(
        who_called(&server).await,
        [Some("work".into()), Some("work".into())]
    );

    let stored = it.proxy.stored();
    assert!(stored.contains("For work"), "{stored}");
    assert_eq!(secrets_in(&stored), [""; 0]);
    assert_eq!(secrets_in(&it.proxy.logs()), [""; 0]);
}

#[tokio::test]
async fn every_key_goes_out_in_its_own_header() {
    let mut random = random();
    let it = Dashboard::start().await;
    let headers = [None, Some("authorization"), Some("x-api-key")];
    let mut servers = Vec::new();
    for header in headers {
        let accounts = |way: &str| -> Value {
            let accounts = ["a", "b", "c"].iter();
            accounts
                .map(|name| (format!("{way}{}", key_of(name)), json!(name)))
                .collect::<serde_json::Map<_, _>>()
                .into()
        };
        servers.push(match header {
            None => TestServer::with_key_in("authorization", accounts("Bearer ")).await,
            Some("authorization") => {
                TestServer::with_key_in("authorization", accounts("Basic ")).await
            }
            Some(name) => TestServer::with_key_in(name, accounts("")).await,
        });
    }
    let mut meant = vec![Vec::new(); headers.len()];
    let mut calls = Vec::new();
    for number in 0..9 {
        let at = random.usize(..headers.len());
        let account = *random.choice(&["a", "b", "c"]).unwrap();
        let key = match headers[at] {
            Some("authorization") => format!("Basic {}", key_of(account)),
            _ => key_of(account),
        };
        let mut new = json!({ "key": key });
        if let Some(header) = headers[at] {
            new["key_header"] = json!(random.choice([header, &header.to_uppercase()]).unwrap());
        }
        let name = format!("login-{number}");
        it.added(&servers[at].url(), &name, new).await;
        calls.push(Call::new(&name, "search", &format!("text {number}")));
        meant[at].push(Call::new(account, "search", &format!("text {number}")));
    }
    for reply in join_all(calls.iter().map(|call| it.proxy.call(call))).await {
        assert!(reply.worked(), "{reply:?}");
    }
    for (server, meant) in servers.iter().zip(meant) {
        let found = mistakes(&meant, &server.calls().await);
        assert!(found.is_empty(), "{found:?}");
    }
}

#[tokio::test]
async fn a_login_that_cant_be_used_isnt_saved() {
    let server = TestServer::locked().await;
    let it = Dashboard::start().await;
    let url = server.url();
    let wrong = key_of("wrong");
    let right = key_of("work");
    let key_in = |header: &str| json!({ "key": right, "key_header": header });
    for (new, why) in [
        (json!({ "key": wrong }), "refuses this key"),
        (key_in("x-api-key"), "refuses this key"),
        (json!({}), "needs a sign-in"),
        (json!({ "key": "" }), "Enter the key"),
        (json!({ "key": " \n" }), "Enter the key"),
        (
            json!({ "key": format!("{right}\n{right}") }),
            "can't be sent",
        ),
        (json!({ "key": format!("{right}é") }), "can't be sent"),
        (
            json!({ "key": right, "note": "é".repeat(201) }),
            "200 characters",
        ),
        (json!({ "key": right, "note": "a\u{7}b" }), "200 characters"),
        (json!({ "key": right, "note": "a\nb" }), "200 characters"),
        (json!({ "key": right, "name": "a__b" }), "lowercase"),
        (
            json!({ "key": right, "profiles": [PROFILE, "unknown"] }),
            "profile is gone",
        ),
        (
            json!({ "key": right, "profiles": ["a\0"] }),
            "profile is gone",
        ),
        (json!({ "key_header": "x-api-key" }), "Enter the key"),
    ] {
        assert_refused(&it.add(&url, "mail", new).await, why);
    }
    for header in [
        "",
        "x api",
        "x:y",
        "é",
        "Host",
        "COOKIE",
        "Mcp-Session-Id",
        "mcp-method",
        "Mcp-Param-Region",
        "Connection",
        "Keep-Alive",
        "Proxy-Authorization",
        "Transfer-Encoding",
        "Upgrade",
        "TE",
        "Trailer",
        "Content-Length",
        "Content-Type",
        "Accept",
        "Last-Event-ID",
    ] {
        assert_refused(
            &it.add(&url, "mail", key_in(header)).await,
            "can't hold a key",
        );
    }
    assert_eq!(it.logins().await, json!([]));

    let new = json!({ "key": right, "note": "é".repeat(200), "profiles": [] });
    it.added(&url, "mail", new).await;
    assert_refused(
        &it.add(&url, "mail", json!({ "key": right })).await,
        "already",
    );
    server.go_down();
    let unreachable = it.add(&url, "other", json!({ "key": right })).await;
    assert_refused(&unreachable, "can't be reached");
    assert_eq!(it.logins().await.as_array().unwrap().len(), 1);
    assert_eq!(it.proxy.tools().await, [""; 0]);
}

#[tokio::test]
async fn a_changed_key_is_tried_first() {
    let header = "x-api-key";
    let accounts = json!({ key_of("old"): "old", key_of("new"): "new" });
    let server = TestServer::with_key_in(header, accounts).await;
    let it = Dashboard::start().await;
    let new = json!({ "key": key_of("old"), "key_header": header, "note": "First" });
    let login = it.added(&server.url(), "mail", new).await;
    let other = json!({ "key": key_of("old"), "key_header": header, "note": "Other" });
    let other = it.added(&server.url(), "other", other).await;

    for (change, why) in [
        (
            json!({ "key": key_of("wrong"), "note": "Second" }),
            "refuses this key",
        ),
        (json!({ "key": "" }), "Enter the key"),
        (
            json!({ "key": key_of("new"), "note": "a\nb" }),
            "200 characters",
        ),
    ] {
        assert_refused(&it.change(&login, change).await, why);
    }
    assert!(it.search("mail", "before").await.worked());

    let changed = it.change(&login, json!({ "key": key_of("new") })).await;
    assert_eq!(changed.status, 200, "{changed:?}");
    let mut expected = with_newer_tools(&login, &changed.message);
    assert_eq!(changed.message, expected);
    assert!(it.search("mail", "after").await.worked());
    assert!(it.search("other", "beside").await.worked());
    let calls = ["old", "new", "old"].map(|account| Some(account.to_owned()));
    assert_eq!(who_called(&server).await, calls);

    for note in ["Second", ""] {
        expected["note"] = json!(note);
        let changed = it.change(&login, json!({ "note": note })).await;
        assert_eq!(
            (changed.status.as_u16(), &changed.message),
            (200, &expected)
        );
    }
    assert!(it.search("mail", "still").await.worked());
    assert_eq!(who_called(&server).await[3], Some("new".into()));
    assert_eq!(it.logins().await, json!([expected, other]));

    server.go_down();
    let unreachable = it.change(&login, json!({ "key": key_of("old") })).await;
    assert_refused(&unreachable, "can't be reached");
    assert_eq!(secrets_in(&it.proxy.stored()), [""; 0]);
}

#[tokio::test]
async fn a_key_in_the_address_is_changed_with_the_address() {
    let server = TestServer::start(&["work", "home"]).await;
    let it = Dashboard::start().await;
    let with = |account: &str| format!("{}?key={}", server.url(), key_of(account));
    let refused = it.add(&with("wrong"), "mail", json!({})).await;
    assert_refused(&refused, "refuses this address");
    let login = it.added(&with("work"), "mail", json!({})).await;
    assert_eq!(login["kind"], "address");
    assert!(it.search("mail", "before").await.worked());

    let elsewhere = TestServer::open().await;
    for (url, why) in [
        (with("wrong"), "refuses this address"),
        (elsewhere.url(), "stays on its server"),
        ("mail".into(), "isn't a web address"),
    ] {
        assert_refused(&it.change(&login, json!({ "url": url })).await, why);
    }
    assert!(it.search("mail", "still").await.worked());
    let changed = it.change(&login, json!({ "url": with("home") })).await;
    assert_eq!(changed.status, 200, "{changed:?}");
    let expected = with_newer_tools(&login, &changed.message);
    assert_eq!(changed.message, expected);
    assert!(it.search("mail", "after").await.worked());
    let calls = ["work", "work", "home"].map(|account| Some(account.to_owned()));
    assert_eq!(who_called(&server).await, calls);
    assert_eq!(elsewhere.record().await, []);

    assert_eq!(it.logins().await, json!([expected]));
    assert_eq!(secrets_in(&it.proxy.stored()), [""; 0]);
    assert_eq!(secrets_in(&it.proxy.logs()), [""; 0]);
}

#[tokio::test]
async fn a_server_that_begins_to_want_a_key_can_get_one() {
    let it = Dashboard::start().await;
    for (name, header) in [("usual", None), ("named", Some("x-api-key"))] {
        let server = TestServer::routing_by(header).await;
        let login = it.added(&server.url(), name, json!({})).await;
        assert_eq!(login["kind"], "open");
        assert!(it.search(name, "without").await.worked());
        let mut change = json!({ "key_header": header });
        if header.is_some() {
            assert_refused(&it.change(&login, change.clone()).await, "Enter the key");
        }
        change["key"] = json!(key_of("work"));
        let changed = it.change(&login, change).await;
        assert_eq!(changed.message["kind"], "key", "{changed:?}");
        assert!(it.search(name, "with").await.worked());
        let expected = ["open", "work"].map(|account| Some(account.to_owned()));
        assert_eq!(who_called(&server).await, expected);
    }
}

#[tokio::test]
async fn a_deleted_login_leaves_nothing_behind() {
    let server = TestServer::locked().await;
    let it = Dashboard::start().await;
    let new =
        json!({ "key": key_of("work"), "note": "Gone soon", "profiles": [PROFILE, "another1"] });
    let stays = it.added(&server.url(), "stays", new.clone()).await;
    let its_tools = it.proxy.tools().await;
    let before = it.proxy.stored();
    let login = it.added(&server.url(), "mail", new.clone()).await;
    it.proxy.turn_off(PROFILE, "mail", "send");
    assert!(it.search("mail", "before").await.worked());

    let deleted = it.delete(&login).await;
    assert_eq!((deleted.status.as_u16(), &*deleted.text), (204, ""));
    let refused = it.search("mail", "after").await;
    assert!(!refused.worked(), "{refused:?}");
    assert_eq!(server.calls().await.len(), 1);
    for tools in [
        it.proxy.tools().await,
        it.tools_of_the_other_profile().await,
    ] {
        assert_eq!(tools, its_tools);
    }
    assert_eq!(it.logins().await, json!([stays]));
    let sealed = |stored: &str| stored.matches(r"\\x").count();
    assert_eq!(sealed(&it.proxy.stored()), sealed(&before));
    assert!(it.search("stays", "works").await.worked());

    assert_refused(&it.delete(&login).await, "gone");
    assert_refused(&it.change(&login, json!({ "note": "a" })).await, "gone");
    let key = json!({ "key": key_of("work") });
    assert_refused(&it.change(&login, key).await, "gone");

    let again = json!({ "key": key_of("work"), "profiles": [PROFILE] });
    it.added(&server.url(), "mail", again).await;
    let tools = it.proxy.tools().await;
    assert!(tools.contains(&"mail__send".to_owned()), "{tools:?}");
    assert_eq!(it.tools_of_the_other_profile().await, its_tools);
}

#[tokio::test]
async fn checking_an_address_says_what_it_needs_and_saves_nothing() {
    let it = Dashboard::start().await;
    let open = TestServer::open().await;
    let found = it.check(&format!(" {}#part", open.url())).await;
    assert_eq!(found.status, 200, "{found:?}");
    let tools = found.message["tools"].as_array().unwrap();
    let reading: Vec<_> = tools.iter().filter(|it| it["effect"] == "read").collect();
    let search =
        json!({ "name": "search", "description": "Search the messages", "effect": "read" });
    assert_eq!((tools.len(), reading), (5, vec![&search]));
    let expected = |url: &str, needs: &str, tools: &Value| {
        json!({
            "url": url,
            "needs": needs,
            "why_no_page": null,
            "callback": format!("{}/signed-in", it.proxy.dashboard()),
            "help": null,
            "reusable": [],
            "tools": tools,
        })
    };
    let expected_here = expected(&open.url(), "nothing", &json!(tools));
    assert_eq!(found.message, expected_here);

    for server in [
        TestServer::locked().await,
        TestServer::on_this_computer(true).await,
    ] {
        let found = it.check(&server.url()).await;
        let expected = expected(&server.url(), "key", &Value::Null);
        assert_eq!(found.message, expected);
    }
    assert_refused(&it.check("notes").await, "isn't a web address");
    assert_refused(
        &it.check("http://nowhere.invalid/mcp").await,
        "can't be reached",
    );
    assert_eq!(it.logins().await, json!([]));
}

#[tokio::test]
async fn a_server_on_this_computer_is_saved_as_localhost() {
    let server = TestServer::on_this_computer(true).await;
    let it = Dashboard::start().await;
    let url = server.url().replace("localhost", "127.0.0.1");
    assert_eq!(it.check(&url).await.message["url"], server.url());
    let login = it
        .added(&url, "mail", json!({ "key": key_of("work") }))
        .await;
    assert_eq!(login["server"], server.url().replace("/mcp", ""));
    let works = it.search("mail", "invoice").await;
    assert!(works.worked(), "{works:?}");
}
