use crate::common;

use common::{old_app::OldApp, *};
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::{collections::HashSet, io::ErrorKind, net::TcpListener};

const MINUTE: i64 = 60;
const DAY: i64 = 24 * 60 * MINUTE;

async fn start(server: &TestServer, profiles: &[&str]) -> (Proxy, Session) {
    start_on(empty_database().await, server, profiles).await
}

async fn start_on(database: Database, server: &TestServer, profiles: &[&str]) -> (Proxy, Session) {
    let login = |id| json!({ "label": id, "url": server.url(), "key": key_of(id) });
    let profile =
        |id: &str| json!({ "id": id, "logins": [id], "key": key_of(&format!("app-{id}")) });
    let logins: Vec<_> = profiles.iter().map(|id| login(*id)).collect();
    let profiles: Vec<_> = profiles.iter().map(|id| profile(id)).collect();
    let proxy = Proxy::start_on(database, &json!({ "logins": logins, "profiles": profiles })).await;
    let me = proxy.signed_in().await;
    (proxy, me)
}

async fn opens(url: &str, access: &str) -> bool {
    let reply = Proxy::list_tools(url, access).await;
    match reply.status.as_u16() {
        200 => true,
        401 => false,
        _ => panic!("{reply:?}"),
    }
}

fn refused(reply: &Reply) -> bool {
    reply.status == 400 && reply.message["error"] == "invalid_grant"
}

#[tokio::test]
async fn an_app_finds_out_where_to_sign_in() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, _) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let public = url.strip_suffix("/p/a/mcp").unwrap();
    let path = "/.well-known/oauth-protected-resource/p/a/mcp";

    let wrong = format!("Bearer {}", "x".repeat(43));
    for headers in [vec![], vec![("authorization", &*wrong)]] {
        let mut request = reqwest::Client::new().post(&url);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let answer = request.send().await.unwrap();
        assert_eq!(answer.status(), 401);
        let challenge = answer.headers()["www-authenticate"].to_str().unwrap();
        let named = format!("resource_metadata=\"{public}{path}\"");
        assert!(challenge.starts_with("Bearer "), "{challenge}");
        assert!(challenge.contains(&named), "{challenge}");
    }

    let profile = proxy.read(path).await.message;
    assert_eq!(profile["resource"], url);
    assert_eq!(profile["authorization_servers"], json!([public]));
    let path = "/.well-known/oauth-authorization-server";
    let sign_in = proxy.read(path).await.message;
    let approval = format!("{public}/oauth/authorize");
    assert_eq!(sign_in["issuer"], public);
    assert_eq!(sign_in["authorization_endpoint"], approval);
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    let query = "state=%0d%0a%22&redirect_uri=http://evil.test/@";
    let page = client.build().unwrap().get(format!("{approval}?{query}"));
    let page = page.send().await.unwrap();
    let expected = format!("{}/approve?{query}", proxy.dashboard());
    assert_eq!(page.headers()["location"], expected);
    assert_eq!(
        sign_in["registration_endpoint"],
        format!("{public}/oauth/register")
    );
    let supported = "authorization_response_iss_parameter_supported";
    assert_eq!(
        sign_in[supported], true,
        "Codex refuses an approval page on another port"
    );
}

#[tokio::test]
async fn an_access_opens_one_profile() {
    let ids = ["a", "b", "c", "d", "e"];
    let server = TestServer::start(&ids).await;
    let (proxy, me) = start(&server, &ids).await;
    let mut random = random();
    let homes: Vec<_> = (0..20).map(|_| *random.choice(&ids).unwrap()).collect();
    let sign_in = async |(at, home): (usize, &&'static str)| {
        let name = format!("App {at}");
        let url = proxy.profile_url(home);
        let (_, tokens) = SmallApp::signed_in(&proxy, &me, &name, &url).await;
        (*home, tokens.access)
    };
    let apps = join_all(homes.iter().enumerate().map(sign_in)).await;
    for id in ids {
        let seeded = key_of(&format!("app-{id}"));
        assert!(opens(&proxy.profile_url(id), &seeded).await);
    }

    let tries = apps
        .iter()
        .flat_map(|app| ids.iter().map(move |id| (app, *id)));
    join_all(tries.map(async |((home, access), id)| {
        let reply = Proxy::list_tools(&proxy.profile_url(id), access).await;
        if id == *home {
            let tools = reply.message["result"]["tools"].as_array().unwrap();
            let own = format!("{id}__");
            assert!(!tools.is_empty(), "{reply:?}");
            for tool in tools {
                assert!(tool["name"].as_str().unwrap().starts_with(&own), "{tool}");
            }
        } else {
            assert_eq!(reply.status, 401, "{home}'s app on {id}: {reply:?}");
        }
    }))
    .await;

    let (home, access) = &apps[0];
    let url = proxy.profile_url(home);
    for _ in 0..50 {
        let mut changed = access.clone().into_bytes();
        let at = random.usize(..changed.len());
        while changed == access.as_bytes() {
            changed[at] = random.alphanumeric() as u8;
        }
        let changed = String::from_utf8(changed).unwrap();
        assert!(!opens(&url, &changed).await, "{access} and {changed}");
    }
    let (before, after) = url.split_once("/p/").unwrap();
    let id = after.strip_suffix("/mcp").unwrap();
    for same_written_otherwise in [
        format!("{before}/p/{id}%2Fmcp%3F/mcp"),
        format!("{before}/p/x%2F..%2F{id}/mcp"),
        format!("{before}/p/{id}%23/mcp"),
        format!("{before}/p/{id}%0A/mcp"),
        format!("{before}/p/%22%C3%A9/mcp"),
    ] {
        let opened = opens(&same_written_otherwise, access).await;
        assert!(!opened, "{same_written_otherwise}");
    }
    assert!(opens(&url, access).await);
}

#[tokio::test]
async fn it_lasts_an_hour_and_renews() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, first) = SmallApp::signed_in(&proxy, &me, "Claude Code", &url).await;
    let (unused, old) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;

    proxy.wait(MINUTE * 59);
    assert!(opens(&url, &first.access).await);
    proxy.wait(MINUTE + 1);
    assert!(!opens(&url, &first.access).await);
    let second = Tokens::from(&app.renew(&proxy, &first).await);
    assert!(opens(&url, &second.access).await);
    let third = Tokens::from(&app.renew(&proxy, &second).await);
    assert!(
        opens(&url, &second.access).await,
        "another copy of the app may still use it"
    );
    assert!(opens(&url, &third.access).await);

    let longer_than_a_repeat_works = MINUTE + 1;
    proxy.wait(longer_than_a_repeat_works);
    let used_again = app.renew(&proxy, &second).await;
    assert!(refused(&used_again), "it may be stolen: {used_again:?}");
    assert!(!opens(&url, &second.access).await);
    assert!(!opens(&url, &third.access).await);
    assert!(refused(&app.renew(&proxy, &third).await));

    proxy.wait(DAY * 89);
    let renewed = Tokens::from(&unused.renew(&proxy, &old).await);
    proxy.wait(DAY * 89);
    let renewed = Tokens::from(&unused.renew(&proxy, &renewed).await);
    assert!(
        opens(&url, &renewed.access).await,
        "each renewal starts the 90 days again"
    );
    proxy.wait(DAY * 91);
    assert!(refused(&unused.renew(&proxy, &renewed).await));
    let me = proxy.sign_in(PASSWORD).await.unwrap();
    assert_eq!(me.apps("a").await, Vec::<Value>::new());
}

#[tokio::test]
async fn an_older_app_keeps_its_session_when_it_renews() {
    let server = TestServer::start(&[PROFILE]).await;
    let (proxy, me) = start(&server, &[PROFILE]).await;
    let (app, first) = SmallApp::signed_in(&proxy, &me, "Claude Code", &proxy.url()).await;
    let (other, others) = SmallApp::signed_in(&proxy, &me, "Codex", &proxy.url()).await;
    let mut old = OldApp::open(&proxy, &first.access).await;

    proxy.wait(MINUTE * 61);
    old.key = Tokens::from(&app.renew(&proxy, &first).await).access;
    let answer = old.call(&Call::new(PROFILE, "send", "renewed")).await;
    assert!(answer["result"]["content"].is_array(), "{answer}");

    old.key = Tokens::from(&other.renew(&proxy, &others).await).access;
    let ping = json!({ "jsonrpc": "2.0", "id": 9, "method": "ping" });
    let status = old.send(reqwest::Method::POST, Some(&ping)).await.status();
    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_code_lasts_a_minute() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Claude Code").await;

    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    proxy.wait(61);
    let reply = app.swap(&proxy, &code, &asking.verifier).await;
    assert!(refused(&reply), "61 seconds old: {reply:?}");
    let listed = me.apps("a").await;
    assert_eq!(listed, Vec::<Value>::new(), "nobody came for this one");

    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    proxy.wait(59);
    let reply = app.swap(&proxy, &code, &asking.verifier).await;
    assert!(opens(&url, &Tokens::from(&reply).access).await);
}

#[tokio::test]
async fn permissions_that_an_app_names_change_nothing() {
    let server = TestServer::start(&["garden", "kitchen"]).await;
    let (proxy, me) = start(&server, &["garden", "kitchen"]).await;
    let (url, other) = (proxy.profile_url("garden"), proxy.profile_url("kitchen"));
    let permissions = format!("openid email profile {other}");
    let mut details = registration("mcp-remote");
    details["scope"] = json!(permissions);
    let registered = proxy.register(&details).await;
    assert_eq!(registered.status, 201, "{registered:?}");
    let id = registered.message["client_id"].as_str().unwrap().to_owned();
    let app = SmallApp { id };

    let mut asking = app.ask(&url);
    let show = async |query: &str| {
        let path = format!("/api/approval?{query}");
        let shown = me.api("GET", &path, &Value::Null).await;
        assert_eq!(shown.status, 200, "{shown:?}");
        shown.message
    };
    let without = show(&asking.query).await;
    asking.query = format!("{}&{}", asking.query, form(&[("scope", &permissions)]));
    assert_eq!(show(&asking.query).await, without);

    let code = me.approve(&asking).await;
    let swapped = proxy
        .token(&[
            ("grant_type", "authorization_code"),
            ("client_id", &app.id),
            ("redirect_uri", RETURNS_TO),
            ("code", &code),
            ("code_verifier", &asking.verifier),
            ("scope", &permissions),
        ])
        .await;
    let first = Tokens::from(&swapped);
    let renewed = proxy
        .token(&[
            ("grant_type", "refresh_token"),
            ("client_id", &app.id),
            ("refresh_token", &first.renewal),
            ("scope", &permissions),
        ])
        .await;
    for tokens in [first, Tokens::from(&renewed)] {
        assert!(opens(&url, &tokens.access).await);
        assert!(!opens(&other, &tokens.access).await);
    }
}

#[tokio::test]
async fn only_a_whole_request_is_shown() {
    let server = TestServer::start(&["garden", "kitchen"]).await;
    let (proxy, me) = start(&server, &["garden", "kitchen"]).await;
    let url = proxy.profile_url("garden");
    let app = SmallApp::register(&proxy, "Small <b>app</b>").await;
    let asking = app.ask(&url);
    let show = async |query: &str| {
        let path = format!("/api/approval?{query}");
        me.api("GET", &path, &Value::Null).await
    };
    let whole = show(&asking.query).await;
    assert_eq!(whole.status, 200, "{whole:?}");
    let expected = json!({
        "says": "Small <b>app</b>",
        "name": "Small <b>app</b>",
        "profile": "garden",
        "logins": [{ "name": "garden", "account": null, "problem": null }],
        "can_change": [],
        "returns_to": RETURNS_TO,
    });
    assert_eq!(whole.message, expected);
    proxy.sql(
        "insert into profile_logins (profile_id, login_id) select 'garden', id from logins where label = 'kitchen'",
    );
    proxy.sql("update logins set problem = 'no_answer' where label = 'kitchen'");
    let whole = show(&asking.query).await;
    let problems_first = json!([
        { "name": "kitchen", "account": null, "problem": "no_answer" },
        { "name": "garden", "account": null, "problem": null },
    ]);
    assert_eq!(whole.message["logins"], problems_first);

    let fields: Vec<(String, String)> = url::form_urlencoded::parse(asking.query.as_bytes())
        .into_owned()
        .collect();
    let changed = |name: &str, value: Option<&str>| {
        let others = fields.iter().filter(|(key, _)| key != name);
        let mut left: Vec<_> = others.map(|(key, value)| (&**key, &**value)).collect();
        left.extend(value.map(|value| (name, value)));
        form(&left)
    };
    let unknown = proxy.profile_url("cellar");
    let public = url.strip_suffix("/p/garden/mcp").unwrap();
    let elsewhere = url.replace("localhost", "machine.example");
    let longer = format!("{url}/more");
    let mut wrong = vec![
        String::new(),
        "%00%ff=&&&=".to_owned(),
        format!("{}&{}", asking.query, form(&[("resource", &url)])),
        changed("redirect_uri", Some("http://127.0.0.1:9/elsewhere")),
        changed("redirect_uri", Some("https://machine.example/back")),
        changed("redirect_uri", Some(&format!("{RETURNS_TO}\0"))),
        changed("client_id", Some("nobody")),
        changed("client_id", Some("no\0body")),
        changed("client_id", Some(&format!("{public}/health"))),
        changed("client_id", Some("https://machine.example/app.json")),
        changed("code_challenge_method", Some("plain")),
    ];
    for resource in [&unknown, public, &elsewhere, &longer, "garden", "\0"] {
        wrong.push(changed("resource", Some(resource)));
    }
    for name in ["resource", "client_id", "code_challenge", "response_type"] {
        wrong.push(changed(name, None));
    }
    for query in wrong {
        let answer = json!({ "query": query, "approve": true });
        for reply in [
            show(&query.replace('\0', "%00")).await,
            me.api("POST", "/api/approval", &answer).await,
        ] {
            assert_eq!(reply.status, 422, "{query}: {reply:?}");
            assert!(reply.message["error"].is_string(), "{query}: {reply:?}");
            for name in ["garden", "kitchen"] {
                assert!(!reply.text.contains(name), "{query}: {reply:?}");
            }
        }
    }

    me.approve(&asking).await;
    let answer = json!({ "query": asking.query, "approve": true });
    let reloaded = show(&asking.query).await;
    assert_eq!(reloaded.status, 422, "{reloaded:?}");
    let approved_again = me.api("POST", "/api/approval", &answer).await;
    assert_eq!(approved_again.status, 422, "{approved_again:?}");
    assert_eq!(me.apps("garden").await.len(), 1);
    assert_eq!(me.apps("kitchen").await.len(), 0);
}

#[tokio::test]
async fn an_approval_names_the_tools_that_can_change_something() {
    let server = TestServer::asking(&["work", "home"]).await;
    let harmless_change = json!({ "readOnlyHint": false, "destructiveHint": false });
    server.says("save", harmless_change).await;
    let login = |id| json!({ "label": id, "url": server.url(), "key": key_of(id) });
    let logins = ["work", "home"];
    let setup = json!({
        "logins": logins.map(login),
        "profiles": [
            { "id": "garden", "logins": logins, "key": APP_KEY },
            { "id": "kitchen", "logins": logins, "key": OTHER_APP_KEY },
        ],
    });
    let proxy = Proxy::start_with(&setup).await;
    let me = proxy.signed_in().await;
    let url = proxy.profile_url("garden");
    Proxy::tools_of(&url, APP_KEY).await;
    for (profile, login, tools) in [
        ("garden", "work", ["delete", "delete_all", "visit"]),
        ("garden", "home", ["save", "send", "visit"]),
        ("garden", "home", ["save", "send", "delete_all"]),
        ("kitchen", "work", ["save", "send", "search"]),
    ] {
        for tool in tools {
            proxy.turn_off(profile, login, tool);
        }
    }
    let on = Proxy::tools_of(&url, APP_KEY).await;
    let reads = ["home__search", "work__search"];
    let changes = ["home__delete", "work__save", "work__send"];
    assert_eq!(
        on,
        [
            "home__delete",
            reads[0],
            "work__save",
            reads[1],
            "work__send"
        ]
    );

    let app = SmallApp::register(&proxy, "Codex").await;
    let path = format!("/api/approval?{}", app.ask(&url).query);
    let shown = me.api("GET", &path, &Value::Null).await;
    assert_eq!(shown.message["can_change"], json!(changes), "{shown:?}");

    proxy.sql("update tools set listed = false where name = 'save'");
    let shown = me.api("GET", &path, &Value::Null).await;
    let still_there = ["home__delete", "work__send"];
    assert_eq!(shown.message["can_change"], json!(still_there), "{shown:?}");
}

#[tokio::test]
async fn removing_one_leaves_the_others() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let (a, b) = (proxy.profile_url("a"), proxy.profile_url("b"));
    let app = SmallApp::register(&proxy, "Codex").await;
    let on_laptop = app.sign_in(&proxy, &me, &a).await;
    let on_desktop = app.sign_in(&proxy, &me, &a).await;
    let on_desktop_for_b = app.sign_in(&proxy, &me, &b).await;

    assert!(opens(&a, &on_laptop.access).await);
    let listed = me.apps("a").await;
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed.iter().all(|app| app["connected_at"].is_string()));
    let (used, unused): (Vec<_>, Vec<_>) = listed
        .iter()
        .partition(|app| app["last_used_at"].is_string());
    assert_eq!((used.len(), unused.len()), (1, 1), "{listed:?}");

    let remove = async |app: &Value| {
        let path = format!("/api/apps/{}", app["id"].as_str().unwrap());
        for already_gone in [false, true] {
            let reply = me.api("DELETE", &path, &Value::Null).await;
            assert_eq!(reply.status, 204, "already gone: {already_gone}, {reply:?}");
        }
    };
    remove(used[0]).await;
    assert!(!opens(&a, &on_laptop.access).await);
    assert!(refused(&app.renew(&proxy, &on_laptop).await));
    assert!(opens(&a, &on_desktop.access).await);
    assert!(opens(&b, &on_desktop_for_b.access).await);
    let left = me.apps("a").await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["id"], unused[0]["id"]);
    let on_desktop = Tokens::from(&app.renew(&proxy, &on_desktop).await);
    let renewed = me.apps("a").await;
    assert_eq!(renewed.len(), 1);
    for same in ["id", "connected_at", "last_used_at"] {
        assert_eq!(renewed[0][same], left[0][same], "{same} changed");
    }

    let asking = app.ask(&a);
    let code = me.approve(&asking).await;
    let listed = me.apps("a").await;
    let without_its_access_yet: Vec<_> = listed
        .iter()
        .filter(|app| app["id"] != left[0]["id"])
        .collect();
    assert_eq!(without_its_access_yet.len(), 1, "{listed:?}");
    remove(without_its_access_yet[0]).await;
    assert_eq!(me.apps("a").await.len(), 1);
    let reply = app.swap(&proxy, &code, &asking.verifier).await;
    assert!(refused(&reply), "{reply:?}");
    assert!(opens(&a, &on_desktop.access).await);

    let unknown = me.api("DELETE", "/api/apps/%00", &Value::Null).await;
    assert_eq!(unknown.status, 204, "{unknown:?}");
}

fn names(apps: &[Value]) -> Vec<&str> {
    apps.iter()
        .map(|app| app["name"].as_str().unwrap())
        .collect()
}

#[tokio::test]
async fn two_copies_of_one_app_have_the_names_i_gave() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let (a, b) = (proxy.profile_url("a"), proxy.profile_url("b"));
    let app = SmallApp::register(&proxy, "Codex").await;
    let sign_in = async |name: &str| {
        let asking = app.ask(&a);
        let reply = me.name(&asking, name).await;
        assert_eq!(reply.status, 200, "{reply:?}");
        let back = reply.message["go"].as_str().unwrap().parse().unwrap();
        let code = parameter(&back, "code").unwrap();
        Tokens::from(&app.swap(&proxy, &code, &asking.verifier).await)
    };
    let laptop = sign_in("  Codex (laptop) ").await;
    let desk = sign_in("Codex (desk)").await;
    let listed = me.apps("a").await;
    assert_eq!(names(&listed), ["Codex (laptop)", "Codex (desk)"]);

    let path = format!("/api/apps/{}", listed[0]["id"].as_str().unwrap());
    me.api("DELETE", &path, &Value::Null).await;
    assert_eq!(names(&me.apps("a").await), ["Codex (desk)"]);
    assert!(!opens(&a, &laptop.access).await);
    assert!(opens(&a, &desk.access).await);
    let removed_name = "Codex (laptop)";
    sign_in(removed_name).await;
    let name_in_another_profile = "Codex (desk)";
    let reply = me.name(&app.ask(&b), name_in_another_profile).await;
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(names(&me.apps("b").await), ["Codex (desk)"]);
}

#[tokio::test]
async fn a_name_starts_with_what_the_app_says_and_counts_up() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let (a, b) = (proxy.profile_url("a"), proxy.profile_url("b"));
    let app = SmallApp::register(&proxy, "Codex").await;
    for expected in ["Codex", "Codex 2", "Codex 3"] {
        let asking = app.ask(&a);
        let shown = me.asked(&asking).await.message;
        assert_eq!(
            (&shown["name"], &shown["says"]),
            (&json!(expected), &json!("Codex"))
        );
        me.approve(&asking).await;
    }
    let second = me.apps("a").await[1]["id"].clone();
    let path = format!("/api/apps/{}", second.as_str().unwrap());
    me.api("DELETE", &path, &Value::Null).await;
    let first_free = me.asked(&app.ask(&a)).await.message["name"].clone();
    assert_eq!(first_free, "Codex 2");
    let in_another_profile = me.asked(&app.ask(&b)).await.message["name"].clone();
    assert_eq!(in_another_profile, "Codex");

    let longer_than_a_name_can_be = "é".repeat(200);
    let long = SmallApp::register(&proxy, &longer_than_a_name_can_be).await;
    for expected in ["é".repeat(60), "é".repeat(58) + " 2"] {
        let asking = long.ask(&a);
        assert_eq!(me.asked(&asking).await.message["name"], expected);
        me.approve(&asking).await;
    }
}

#[tokio::test]
async fn a_name_that_doesnt_work_can_be_changed() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Codex").await;
    me.approve(&app.ask(&url)).await;

    let asking = app.ask(&url);
    let taken = me.name(&asking, " Codex ").await;
    assert_eq!(taken.status, 409, "{taken:?}");
    let sentence = "This profile already has an app with this name.";
    assert_eq!(taken.message["error"], sentence);
    for name in ["", "  ", &"é".repeat(61), "a\nb", "a\0b"] {
        let reply = me.name(&asking, name).await;
        assert_eq!(reply.status, 409, "{name:?}: {reply:?}");
    }
    let without = json!({ "query": asking.query, "approve": true });
    let reply = me.api("POST", "/api/approval", &without).await;
    assert_eq!(reply.status, 409, "{reply:?}");
    assert_eq!(me.apps("a").await.len(), 1);
    let reply = me.name(&asking, &"é".repeat(60)).await;
    assert_eq!(reply.status, 200, "{reply:?}");

    proxy.sql(
        "create function save_slowly() returns trigger language plpgsql as $$ begin
           perform pg_sleep(1);
           return null;
         end $$;
         create trigger save_slowly after insert on app_access for each row execute function save_slowly()",
    );
    let requests: Vec<_> = (0..8).map(|_| app.ask(&url)).collect();
    let replies = join_all(requests.iter().map(|it| me.name(it, "Same"))).await;
    let count = |status| replies.iter().filter(|it| it.status == status).count();
    assert_eq!((count(200), count(409)), (1, 7), "{replies:?}");
}

#[tokio::test]
async fn an_approval_that_no_app_came_for_leaves_its_name() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let app = SmallApp::register(&proxy, "Codex").await;
    let url = proxy.profile_url("a");
    me.approve(&app.ask(&url)).await;
    proxy.wait(2 * MINUTE);
    let asking = app.ask(&url);
    assert_eq!(me.asked(&asking).await.message["name"], "Codex");
    let reply = me.name(&asking, "Codex").await;
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(names(&me.apps("a").await), ["Codex"]);
}

#[tokio::test]
async fn the_date_of_connecting_stays() {
    let server = TestServer::start(&["a"]).await;
    let (mut proxy, me) = start_on(postgres_of_its_own().await, &server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, mut tokens) = SmallApp::signed_in(&proxy, &me, "Claude Code", &url).await;
    let (_, forgotten) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let waits = SmallApp::register(&proxy, "Codex").await;
    let asking = waits.ask(&url);
    me.approve(&asking).await;
    let challenge = parameter(
        &format!("http://x/?{}", asking.query).parse().unwrap(),
        "code_challenge",
    )
    .unwrap();
    let before = me.apps("a").await;
    for _ in 0..3 {
        proxy.wait(DAY * 60);
        tokens = Tokens::from(&app.renew(&proxy, &tokens).await);
    }
    assert!(proxy.stored().contains(&challenge));
    proxy.restart().await;
    wait_for("The cleaning after a start", async || {
        (!proxy.stored().contains(&challenge)).then_some(())
    })
    .await;

    let me = proxy.sign_in(PASSWORD).await.unwrap();
    let after = me.apps("a").await;
    assert_eq!(after.len(), 1);
    assert_eq!(after[0]["connected_at"], before[0]["connected_at"]);
    assert!(opens(&url, &tokens.access).await);
    assert!(!opens(&url, &forgotten.access).await);
}

#[tokio::test]
async fn any_app_on_this_computer_can_register() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (website, own_kind_of_link, no_address) = ("https://app.example/back", "app://back", 1);
    let mut details = registration("  Any app  ");
    details["redirect_uris"] = json!([
        website,
        own_kind_of_link,
        no_address,
        "http://localhost/one",
        "http://127.0.0.1:1234/two?x=y",
        "http://[::1]:5/",
    ]);
    details["grant_types"] = json!(["authorization_code", "refresh_token"]);
    details["token_endpoint_auth_method"] = json!("client_secret_post");
    details["scope"] = json!("everything");
    let reply = proxy.register(&details).await;
    assert_eq!(reply.status, 201, "{reply:?}");
    let on_this_computer = [
        "http://localhost/one",
        "http://127.0.0.1:1234/two?x=y",
        "http://[::1]:5/",
    ];
    assert_eq!(reply.message["client_name"], "Any app");
    assert_eq!(reply.message["redirect_uris"], json!(on_this_computer));
    assert_eq!(
        reply.message["grant_types"],
        json!(["authorization_code", "refresh_token"])
    );
    assert_eq!(reply.message["token_endpoint_auth_method"], "none");
    assert!(reply.message.get("client_secret").is_none());
    let app = SmallApp {
        id: reply.message["client_id"].as_str().unwrap().to_owned(),
    };

    let ask = |back: &str| {
        let asking = app.ask(&url);
        let query = asking.query.replace(
            &form(&[("redirect_uri", RETURNS_TO)]),
            &form(&[("redirect_uri", back)]),
        );
        Asking { query, ..asking }
    };
    for (back, start) in [
        (
            "http://localhost:4567/one",
            "http://localhost:4567/one?code=",
        ),
        (
            "http://127.0.0.1:1/two?x=y",
            "http://127.0.0.1:1/two?x=y&code=",
        ),
        ("http://[::1]:65535/", "http://[::1]:65535/?code="),
        ("http://[::1]:65535", "http://[::1]:65535/?code="),
    ] {
        let asking = ask(back);
        let shown = me
            .api(
                "GET",
                &format!("/api/approval?{}", asking.query),
                &Value::Null,
            )
            .await;
        assert_eq!(shown.message["says"], "Any app");
        assert!(
            start.starts_with(shown.message["returns_to"].as_str().unwrap()),
            "{shown:?}"
        );
        let went = me.answer(&asking, true).await;
        assert!(went.as_str().starts_with(start), "{went}");
        let code = parameter(&went, "code").unwrap();
        let without_an_address = [
            ("grant_type", "authorization_code"),
            ("client_id", &*app.id),
            ("code", &*code),
            ("code_verifier", &*asking.verifier),
        ];
        let mut with_a_wrong_one = without_an_address.to_vec();
        with_a_wrong_one.push(("redirect_uri", RETURNS_TO));
        assert!(refused(&proxy.token(&with_a_wrong_one).await));
        let tokens = Tokens::from(&proxy.token(&without_an_address).await);
        assert!(opens(&url, &tokens.access).await);
    }
    for differs_in_more_than_the_port in [
        "http://localhost:1/two?x=y",
        "http://127.0.0.1:1/one",
        "http://127.0.0.1:1/two",
        "http://127.0.0.1:1/two?x=z",
        "http://localhost:1/one/",
        "https://app.example/back",
        "app://back",
    ] {
        let shown = me
            .api(
                "GET",
                &format!("/api/approval?{}", ask(differs_in_more_than_the_port).query),
                &Value::Null,
            )
            .await;
        assert_eq!(
            shown.status, 422,
            "{differs_in_more_than_the_port}: {shown:?}"
        );
    }

    let same_details = proxy.register(&details).await;
    assert_eq!(same_details.message["client_id"], app.id);
    let mut nameless = registration("x");
    nameless.as_object_mut().unwrap().remove("client_name");
    let reply = proxy.register(&nameless).await;
    assert_eq!(reply.message["client_name"], "An app without a name");
}

#[tokio::test]
async fn an_app_can_sign_out() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, kept) = SmallApp::signed_in(&proxy, &me, "App", &url).await;
    for renewal in [true, false] {
        let first = app.sign_in(&proxy, &me, &url).await;
        let tokens = Tokens::from(&app.renew(&proxy, &first).await);
        assert_eq!(proxy.revoke("x").await.status, 200);
        assert_eq!(me.apps("a").await.len(), 2);
        let which = if renewal {
            &tokens.renewal
        } else {
            &tokens.access
        };
        assert_eq!(proxy.revoke(which).await.status, 200);
        assert!(!opens(&url, &first.access).await);
        assert!(!opens(&url, &tokens.access).await);
        assert!(refused(&app.renew(&proxy, &tokens).await));
        assert_eq!(me.apps("a").await.len(), 1);
    }
    assert!(opens(&url, &kept.access).await);
}

#[tokio::test]
async fn only_harmless_apps_can_register() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let name = "é".repeat(200);
    let app = SmallApp::register(&proxy, &name).await;
    assert_eq!(me.asked(&app.ask(&url)).await.message["says"], name);

    let with =
        |name: &str, addresses: Value| json!({ "client_name": name, "redirect_uris": addresses });
    let long: Vec<_> = (0..200)
        .map(|at| format!("http://localhost/{at}/callback"))
        .collect();
    let (metadata, address) = ("invalid_client_metadata", "invalid_redirect_uri");
    for (details, error) in [
        (with(&"é".repeat(201), json!([RETURNS_TO])), metadata),
        (with("", json!([RETURNS_TO])), metadata),
        (with("   ", json!([RETURNS_TO])), metadata),
        (with("App\u{0}", json!([RETURNS_TO])), metadata),
        (with("App\nTrusted by you", json!([RETURNS_TO])), metadata),
        (with("App", json!(long)), metadata),
        (with("App", json!([])), address),
        (with("App", json!(RETURNS_TO)), address),
        (with("App", json!(["javascript:alert(1)"])), address),
        (
            with("App", json!(["data:text/html,<script>alert(1)</script>"])),
            address,
        ),
        (with("App", json!(["file:///etc/hosts"])), address),
        (
            with("App", json!(["https://machine.example/back"])),
            address,
        ),
        (json!([]), address),
        (json!("x"), address),
    ] {
        let reply = proxy.register(&details).await;
        assert_eq!(reply.status, 400, "{details}: {reply:?}");
        assert_eq!(reply.message["error"], error, "{details}");
        let without_registering = SmallApp::forged(&details);
        let asking = without_registering.ask(&url);
        let shown = me
            .api(
                "GET",
                &format!("/api/approval?{}", asking.query),
                &Value::Null,
            )
            .await;
        assert_eq!(shown.status, 422, "{details}: {shown:?}");
    }
    let mut huge = registration("App");
    huge["software_statement"] = json!("x".repeat(100_000));
    assert!(proxy.register(&huge).await.status.is_client_error());
}

#[tokio::test]
async fn declining_gives_nothing() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let asking = app.ask(&proxy.profile_url("a"));
    let back = me.answer(&asking, false).await;
    assert!(back.as_str().starts_with(RETURNS_TO), "{back}");
    for (name, expected) in [
        ("error", Some("access_denied")),
        ("state", Some("made-up-state")),
        ("code", None),
    ] {
        assert_eq!(parameter(&back, name).as_deref(), expected, "{name}");
    }
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    let approved = me.answer(&app.ask(&proxy.profile_url("a")), true).await;
    assert_eq!(parameter(&approved, "state").unwrap(), "made-up-state");
    assert_eq!(parameter(&approved, "error"), None);
    assert_eq!(me.apps("a").await.len(), 1);
}

#[tokio::test]
async fn an_app_can_tell_which_server_answered() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let issuer = proxy.read("/.well-known/oauth-authorization-server").await;
    let issuer = issuer.message["issuer"].as_str().unwrap();
    for approve in [true, false] {
        let asking = app.ask(&proxy.profile_url("a"));
        let back = me.answer(&asking, approve).await;
        assert_eq!(parameter(&back, "iss").as_deref(), Some(issuer), "{back}");
    }
}

#[tokio::test]
async fn a_code_is_swapped_with_the_address_as_the_app_wrote_it() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let as_written = "HTTP://127.0.0.1:09/callback";
    let asking = app.ask(&proxy.profile_url("a"));
    let query = asking.query.replace(
        &form(&[("redirect_uri", RETURNS_TO)]),
        &form(&[("redirect_uri", as_written)]),
    );
    let verifier = asking.verifier.clone();
    let code = me.approve(&Asking { query, ..asking }).await;
    let reply = proxy
        .token(&[
            ("grant_type", "authorization_code"),
            ("client_id", &app.id),
            ("redirect_uri", as_written),
            ("code", &code),
            ("code_verifier", &verifier),
        ])
        .await;
    assert_eq!(reply.status, 200, "{reply:?}");
}

#[tokio::test]
async fn registering_stores_nothing() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let app = SmallApp::register(&proxy, "Passing by").await;
    let is_stored = || proxy.stored().contains("Passing by") || proxy.stored().contains(&app.id);
    assert!(!is_stored());
    app.sign_in(&proxy, &me, &proxy.profile_url("a")).await;
    assert!(is_stored());
}

#[tokio::test]
async fn an_id_opens_nothing_until_i_approve() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let registered = SmallApp::register(&proxy, "Codex").await;
    let made_up = SmallApp::forged(&json!({ "client_name": "App", "redirect_uris": [RETURNS_TO] }));
    for app in [registered, made_up] {
        let asking = app.ask(&url);
        assert_eq!(me.asked(&asking).await.status, 200);
        assert!(!opens(&url, &app.id).await);
        let reply = app.swap(&proxy, &app.id, &asking.verifier).await;
        assert!(refused(&reply), "{reply:?}");
        let renewal = Tokens {
            access: String::new(),
            renewal: app.id.clone(),
        };
        let reply = app.renew(&proxy, &renewal).await;
        assert!(refused(&reply), "{reply:?}");
        assert_eq!(proxy.revoke(&app.id).await.status, 200);
    }
    assert_eq!(me.apps("a").await, Vec::<Value>::new());
}

#[tokio::test]
async fn nobody_learns_which_profiles_exist() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, _) = start(&server, &["a"]).await;
    let mut answers = Vec::new();
    for id in ["a", "unknown"] {
        let path = format!("/p/{id}/mcp");
        let about = proxy
            .read(&format!("/.well-known/oauth-protected-resource{path}"))
            .await;
        assert_eq!(about.message["resource"], proxy.profile_url(id));
        let post = reqwest::Client::new().post(proxy.profile_url(id));
        let refusal = post.bearer_auth("wrong").send().await.unwrap();
        let status = refusal.status();
        let header = refusal.headers()["www-authenticate"].to_str().unwrap();
        let header = header.replace(&path, "");
        let body = refusal.text().await.unwrap();
        let about = (about.status, about.text.replace(&path, ""));
        answers.push((about, status, header, body));
    }
    assert_eq!(answers[0], answers[1]);
}

#[tokio::test]
async fn it_never_visits_an_address_that_an_app_names() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let visited = TcpListener::bind("127.0.0.1:0").unwrap();
    visited.set_nonblocking(true).unwrap();
    let address = format!("http://{}/app.json", visited.local_addr().unwrap());

    let app = SmallApp {
        id: address.clone(),
    };
    let asking = app.ask(&proxy.profile_url("a"));
    assert_eq!(me.asked(&asking).await.status, 422);
    assert_eq!(me.name(&asking, "App").await.status, 422);
    let reply = app.swap(&proxy, "code", &asking.verifier).await;
    assert!(refused(&reply), "{reply:?}");

    let mut details = registration("App");
    details["redirect_uris"] = json!([address]);
    for name in ["client_uri", "logo_uri", "jwks_uri"] {
        details[name] = json!(address);
    }
    assert_eq!(proxy.register(&details).await.status, 201);
    let asking = SmallApp::forged(&details).ask(&proxy.profile_url("a"));
    let query = asking.query.replace(
        &form(&[("redirect_uri", RETURNS_TO)]),
        &form(&[("redirect_uri", &address)]),
    );
    let asking = Asking { query, ..asking };
    assert_eq!(me.asked(&asking).await.status, 200);

    let visit = visited.accept().map(|(_, visitor)| visitor);
    assert_eq!(visit.unwrap_err().kind(), ErrorKind::WouldBlock);
}

#[tokio::test]
async fn no_access_is_ever_shown() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start_on(postgres_of_its_own().await, &server, &["a", "b"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let first = Tokens::from(&app.swap(&proxy, &code, &asking.verifier).await);
    let second = Tokens::from(&app.renew(&proxy, &first).await);
    let unused = me.approve(&app.ask(&url)).await;

    let bearer = format!("Bearer {}", second.access);
    let call = json!({ "name": "a__send", "arguments": { "text": "hello" } });
    let headers = [("authorization", &*bearer)];
    let used = Proxy::send_to(&url, &headers, "tools/call", call.clone()).await;
    assert!(used.worked(), "{used:?}");
    let misused = [
        Proxy::send_to(&proxy.profile_url("b"), &headers, "tools/call", call).await,
        Proxy::list_tools(&proxy.profile_url("b"), &first.access).await,
        Proxy::list_tools(&url, &second.renewal).await,
        app.swap(&proxy, &second.access, &asking.verifier).await,
        app.swap(&proxy, &unused, &"v".repeat(43)).await,
        proxy.token(&[("refresh_token", &second.renewal)]).await,
    ];
    assert!(misused.iter().all(|it| it.status.is_client_error()));
    proxy.stop_database();
    let failed = tokio::join!(
        Proxy::list_tools(&url, &second.access),
        app.renew(&proxy, &second),
        app.swap(&proxy, &unused, &asking.verifier),
    );
    let failed = [failed.0, failed.1, failed.2];
    proxy.start_database().await;

    let record = server.record().await;
    assert!(!record.is_empty());
    for request in &record {
        let account = request.account.as_deref();
        assert_eq!(account, Some("a"), "not the login's key: {request:?}");
    }
    let places = [
        ("the database", proxy.stored()),
        ("the logs", proxy.logs()),
        ("the record", format!("{record:?}")),
        ("an answer", format!("{used:?} {misused:?} {failed:?}")),
    ];
    assert!(places[0].1.contains("Claude Code"));
    assert!(places[1].1.contains("A request failed"));
    let secrets = [
        &code,
        &unused,
        &first.access,
        &first.renewal,
        &second.access,
        &second.renewal,
    ];
    let parts: HashSet<_> = [&first, &second]
        .iter()
        .flat_map(|it| [&it.access[..], &it.renewal[..43], &it.renewal[43..]])
        .collect();
    assert_eq!(parts.len(), 5, "only what finds the access is the same");
    for tokens in [&first, &second] {
        assert!(
            !tokens.access.contains(&tokens.renewal[..43]),
            "one token gives the other one away"
        );
    }
    for (place, text) in places {
        for secret in secrets {
            let end = &secret[secret.len() - 40..];
            assert!(!text.contains(end), "{place} shows {secret}:\n{text}");
            let as_postgres_shows_bytes: String =
                end.bytes().map(|it| format!("{it:02x}")).collect();
            assert!(
                !text.contains(&as_postgres_shows_bytes),
                "{place} holds {secret}:\n{text}"
            );
        }
    }
}

#[tokio::test]
async fn a_removed_app_cant_answer_its_question() {
    let server = TestServer::asking(&[PROFILE]).await;
    let (proxy, me) = start(&server, &[PROFILE]).await;
    let url = proxy.url();
    let app = SmallApp::register(&proxy, "Codex").await;
    let tokens = app.sign_in(&proxy, &me, &url).await;
    let session = OldApp::open(&proxy, &tokens.access).await;
    let mut call = session.begin(&Call::new(PROFILE, "delete", "mine")).await;
    let question = call.question().await;

    let id = me.apps(PROFILE).await[0]["id"].clone();
    let path = format!("/api/apps/{}", id.as_str().unwrap());
    me.api("DELETE", &path, &Value::Null).await;
    assert_eq!(session.answer(&question, "accept").await, 401);
    assert!(refused(&app.renew(&proxy, &tokens).await));
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert!(server.deleted().await.is_empty());
}

fn assert_stored(proxy: &Proxy, condition: &str, otherwise: &str) {
    proxy.sql(&format!(
        "do $$ begin assert ({condition}), '{otherwise}'; end $$"
    ));
}

async fn tidy_up_by_starting_again(proxy: &mut Proxy) {
    let deleted_last = "COPY public.sessions (hash, last_used_at) FROM stdin;\n";
    let nothing_left = format!("{deleted_last}\\.\n");
    proxy.sign_in(PASSWORD).await.unwrap();
    proxy.sql("update sessions set last_used_at = 'epoch'");
    assert!(!proxy.stored().contains(&nothing_left));

    proxy.restart().await;
    wait_for("The cleaning after a start", async || {
        proxy.stored().contains(&nothing_left).then_some(())
    })
    .await;
}

#[tokio::test]
async fn only_what_has_ended_is_deleted() {
    let server = TestServer::start(&["a"]).await;
    let (mut proxy, me) = start_on(postgres_of_its_own().await, &server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, first) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let (claude, other) = SmallApp::signed_in(&proxy, &me, "Claude Code", &url).await;
    let lost = Tokens::from(&app.renew(&proxy, &first).await);
    claude.renew(&proxy, &other).await;

    proxy.wait(DAY * 80);
    tidy_up_by_starting_again(&mut proxy).await;
    let again = Tokens::from(&app.renew(&proxy, &first).await);
    assert_eq!(again.access, lost.access);
    assert!(opens(&url, &again.access).await);
    app.renew(&proxy, &again).await;
    assert_stored(
        &proxy,
        "(select count(salt) = 2 and count(distinct salt) = 2 and min(length(salt)) = 32 from app_access)",
        "whoever once had an old token can make the new ones",
    );

    proxy.wait(DAY * 15);
    tidy_up_by_starting_again(&mut proxy).await;
    assert_stored(
        &proxy,
        "(select count(*) from app_access) = 1",
        "an app that was unused for 90 days is still there",
    );
    assert_stored(
        &proxy,
        "(select count(*) from app_tokens) = 2",
        "only what is older than 90 days goes",
    );

    let me = proxy.sign_in(PASSWORD).await.unwrap();
    let id = me.apps("a").await[0]["id"].clone();
    let path = format!("/api/apps/{}", id.as_str().unwrap());
    me.api("DELETE", &path, &Value::Null).await;
    assert_stored(
        &proxy,
        "(select count(*) from app_tokens) = 0",
        "a removed app left a token",
    );
}
