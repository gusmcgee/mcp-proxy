//! What apps get when they sign in through the browser, tried with a small made-up app.

mod common;

use common::{old_app::OldApp, *};
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::collections::HashSet;

/// In seconds.
const MINUTE: i64 = 60;
const DAY: i64 = 24 * 60 * MINUTE;

/// A proxy with these profiles, and me on its dashboard. Each has a login of the same name, with its own account on the server.
async fn start(server: &TestServer, profiles: &[&str]) -> (Proxy, Session) {
    let login = |id| json!({ "label": id, "url": server.url(), "key": key_of(id) });
    let profile = |id| json!({ "id": id, "logins": [id], "key": key_of(&format!("app-{id}")) });
    let logins: Vec<_> = profiles.iter().map(|id| login(*id)).collect();
    let profiles: Vec<_> = profiles.iter().map(|id| profile(*id)).collect();
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": profiles })).await;
    let me = proxy.signed_in().await;
    (proxy, me)
}

/// Whether this access opens the profile with this URL. Otherwise it has to be refused.
async fn opens(url: &str, access: &str) -> bool {
    let reply = Proxy::list_tools(url, access).await;
    match reply.status.as_u16() {
        200 => true,
        401 => false,
        _ => panic!("{reply:?}"),
    }
}

/// Whether this is the refusal that tells an app to sign in again.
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

    let wrong = format!("Bearer oat_{}", "x".repeat(40));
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
    // Without this, Codex refuses a page on another port.
    let supported = "authorization_response_iss_parameter_supported";
    assert_eq!(sign_in[supported], true);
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
    // Other ways to write the address of the same profile.
    let (before, after) = url.split_once("/p/").unwrap();
    let id = after.strip_suffix("/mcp").unwrap();
    for other in [
        format!("{before}/p/{id}%2Fmcp%3F/mcp"),
        format!("{before}/p/x%2F..%2F{id}/mcp"),
        format!("{before}/p/{id}%23/mcp"),
        format!("{before}/p/{id}%0A/mcp"),
        format!("{before}/p/%22%C3%A9/mcp"),
    ] {
        assert!(!opens(&other, access).await, "{other}");
    }
    assert!(opens(&url, access).await);
}

#[tokio::test]
async fn an_access_lasts_an_hour() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (_, tokens) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    proxy.wait(MINUTE * 59);
    assert!(opens(&url, &tokens.access).await);
    proxy.wait(MINUTE + 1);
    assert!(!opens(&url, &tokens.access).await);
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
    // The same app may run several times at once, so the one before lasts its hour.
    assert!(opens(&url, &second.access).await);
    assert!(opens(&url, &third.access).await);

    // Whoever renews with a used one may have stolen it, so everything stops. An app that asks again at once may not.
    proxy.wait(61);
    assert!(refused(&app.renew(&proxy, &second).await));
    assert!(!opens(&url, &second.access).await);
    assert!(!opens(&url, &third.access).await);
    assert!(refused(&app.renew(&proxy, &third).await));

    // Each renewal starts the 90 days again.
    proxy.wait(DAY * 89);
    let renewed = Tokens::from(&unused.renew(&proxy, &old).await);
    proxy.wait(DAY * 89);
    let renewed = Tokens::from(&unused.renew(&proxy, &renewed).await);
    assert!(opens(&url, &renewed.access).await);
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
async fn a_code_works_once_and_only_for_its_app() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let other = SmallApp::register(&proxy, "Codex").await;

    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let reply = other.swap(&proxy, &code, &asking.verifier).await;
    assert!(refused(&reply), "another app's: {reply:?}");
    let reply = app.swap(&proxy, &code, &"v".repeat(43)).await;
    assert!(refused(&reply), "a wrong verifier: {reply:?}");

    // Of many tries at once with the right one, one works. The others look like theft, which ends that one too.
    let tries = (0..20).map(|_| app.swap(&proxy, &code, &asking.verifier));
    let (worked, others): (Vec<_>, Vec<_>) = join_all(tries)
        .await
        .into_iter()
        .partition(|reply| reply.status == 200);
    assert_eq!(worked.len(), 1);
    assert!(others.iter().all(refused), "{others:?}");
    assert!(!opens(&url, &Tokens::from(&worked[0]).access).await);

    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    proxy.wait(61);
    let reply = app.swap(&proxy, &code, &asking.verifier).await;
    assert!(refused(&reply), "61 seconds old: {reply:?}");
    // One that nobody took back is no access.
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    proxy.wait(59);
    let reply = app.swap(&proxy, &code, &asking.verifier).await;
    assert!(opens(&url, &Tokens::from(&reply).access).await);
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
        "logins": [{ "name": "garden" }],
        "returns_to": RETURNS_TO,
    });
    assert_eq!(whole.message, expected);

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
        // It doesn't go and look at an address that a stranger can choose.
        changed("client_id", Some(&format!("{public}/health"))),
        changed("client_id", Some("https://machine.example/app.json")),
        changed("code_challenge_method", Some("plain")),
        changed("scope", Some("everything")),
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

    // Approved once, it's used up. That stops a page that's loaded again.
    me.approve(&asking).await;
    let answer = json!({ "query": asking.query, "approve": true });
    assert_eq!(show(&asking.query).await.status, 422);
    let again = me.api("POST", "/api/approval", &answer).await;
    assert_eq!(again.status, 422, "{again:?}");
    assert_eq!(me.apps("garden").await.len(), 1);
    assert_eq!(me.apps("kitchen").await.len(), 0);
}

#[tokio::test]
async fn removing_one_leaves_the_others() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let (a, b) = (proxy.profile_url("a"), proxy.profile_url("b"));
    let app = SmallApp::register(&proxy, "Codex").await;
    // The same app on two computers, and on the second one with another profile too.
    let first = app.sign_in(&proxy, &me, &a).await;
    let second = app.sign_in(&proxy, &me, &a).await;
    let third = app.sign_in(&proxy, &me, &b).await;

    assert!(opens(&a, &first.access).await);
    let listed = me.apps("a").await;
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(listed.iter().all(|app| app["connected_at"].is_string()));
    let (used, unused): (Vec<_>, Vec<_>) = listed
        .iter()
        .partition(|app| app["last_used_at"].is_string());
    assert_eq!((used.len(), unused.len()), (1, 1), "{listed:?}");

    let remove = async |app: &Value| {
        let path = format!("/api/apps/{}", app["id"].as_str().unwrap());
        // It's no problem if it's already gone.
        for _ in 0..2 {
            let reply = me.api("DELETE", &path, &Value::Null).await;
            assert_eq!(reply.status, 204, "{reply:?}");
        }
    };
    remove(used[0]).await;
    assert!(!opens(&a, &first.access).await);
    assert!(refused(&app.renew(&proxy, &first).await));
    assert!(opens(&a, &second.access).await);
    assert!(opens(&b, &third.access).await);
    let left = me.apps("a").await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["id"], unused[0]["id"]);
    // A renewed access is still the same one.
    let second = Tokens::from(&app.renew(&proxy, &second).await);
    let renewed = me.apps("a").await;
    assert_eq!(renewed.len(), 1);
    for same in ["id", "connected_at", "last_used_at"] {
        assert_eq!(renewed[0][same], left[0][same], "{same}");
    }

    // One that was approved, but hasn't come for its access yet.
    let asking = app.ask(&a);
    let code = me.approve(&asking).await;
    let listed = me.apps("a").await;
    let waiting: Vec<_> = listed
        .iter()
        .filter(|app| app["id"] != left[0]["id"])
        .collect();
    assert_eq!(waiting.len(), 1, "{listed:?}");
    remove(waiting[0]).await;
    assert_eq!(me.apps("a").await.len(), 1);
    let reply = app.swap(&proxy, &code, &asking.verifier).await;
    assert!(refused(&reply), "{reply:?}");
    assert!(opens(&a, &second.access).await);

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
    // Its name is free again, and another profile may have the same one.
    sign_in("Codex (laptop)").await;
    let reply = me.name(&app.ask(&b), "Codex (desk)").await;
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
    // The first number that's free, in this profile.
    let second = me.apps("a").await[1]["id"].clone();
    let path = format!("/api/apps/{}", second.as_str().unwrap());
    me.api("DELETE", &path, &Value::Null).await;
    assert_eq!(me.asked(&app.ask(&a)).await.message["name"], "Codex 2");
    assert_eq!(me.asked(&app.ask(&b)).await.message["name"], "Codex");

    // What the app says can be longer than a name, and the number still has to fit.
    let long = SmallApp::register(&proxy, &"é".repeat(200)).await;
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

    // Of several at once, one gets it. The first takes a while to be saved, so the others come before that.
    proxy.sql(
        "create function wait() returns trigger language plpgsql as $$ begin
           perform pg_sleep(1);
           return null;
         end $$;
         create trigger wait after insert on app_access for each row execute function wait()",
    );
    let requests: Vec<_> = (0..8).map(|_| app.ask(&url)).collect();
    let replies = join_all(requests.iter().map(|it| me.name(it, "Same"))).await;
    let count = |status| replies.iter().filter(|it| it.status == status).count();
    assert_eq!((count(200), count(409)), (1, 7), "{replies:?}");
}

/// Such as when the app was closed before it came for its access.
#[tokio::test]
async fn an_approval_that_ended_leaves_its_name() {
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
    let (mut proxy, me) = start(&server, &["a"]).await;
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
    // It deletes what has expired each time that it starts.
    proxy.restart().await;
    wait_for("The cleaning", async || {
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
    // Also the website of an app and its own kind of link. It learns that these don't count.
    let mut details = registration("  Any app  ");
    details["redirect_uris"] = json!([
        "https://app.example/back",
        "app://back",
        1,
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

    // Each time it may take another free port, but nothing else may differ.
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
        // The newest version of OAuth has apps leave out the address here.
        let fields = [
            ("grant_type", "authorization_code"),
            ("client_id", &*app.id),
            ("code", &*code),
            ("code_verifier", &*asking.verifier),
        ];
        let mut wrong = fields.to_vec();
        wrong.push(("redirect_uri", RETURNS_TO));
        assert!(refused(&proxy.token(&wrong).await));
        assert!(opens(&url, &Tokens::from(&proxy.token(&fields).await).access).await);
    }
    for back in [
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
                &format!("/api/approval?{}", ask(back).query),
                &Value::Null,
            )
            .await;
        assert_eq!(shown.status, 422, "{back}: {shown:?}");
    }

    // A name is optional. Two apps with the same details are the same app.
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
        // Making up an ID with it is no way around.
        let asking = SmallApp::forged(&details).ask(&url);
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
    let issuer = proxy.profile_url("a").replace("/p/a/mcp", "");
    for (name, expected) in [
        ("error", Some("access_denied")),
        ("state", Some("made-up-state")),
        ("iss", Some(&*issuer)),
        ("code", None),
    ] {
        assert_eq!(parameter(&back, name).as_deref(), expected, "{name}");
    }
    assert_eq!(me.apps("a").await, Vec::<Value>::new());

    // Approving sends the same things back, and a code.
    let back = me.answer(&app.ask(&proxy.profile_url("a")), true).await;
    assert_eq!(parameter(&back, "state").unwrap(), "made-up-state");
    assert_eq!(parameter(&back, "iss").unwrap(), issuer);
    assert_eq!(parameter(&back, "error"), None);
    assert_eq!(me.apps("a").await.len(), 1);
}

#[tokio::test]
async fn a_database_that_is_down_is_no_refusal() {
    let server = TestServer::start(&["a"]).await;
    let (proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, tokens) = SmallApp::signed_in(&proxy, &me, "Claude Code", &url).await;
    let asking = app.ask(&url);
    let approval = format!("/api/approval?{}", asking.query);

    proxy.stop_database();
    let (listed, renewed, ended, shown) = tokio::join!(
        Proxy::list_tools(&url, &tokens.access),
        app.renew(&proxy, &tokens),
        proxy.revoke(&tokens.access),
        me.api("GET", &approval, &Value::Null),
    );
    for reply in [listed, renewed, ended, shown] {
        assert_eq!(reply.status, 503, "{reply:?}");
    }
    proxy.start_database().await;

    let tokens = Tokens::from(&app.renew(&proxy, &tokens).await);
    assert!(opens(&url, &tokens.access).await);
}

#[tokio::test]
async fn no_access_is_ever_shown() {
    let server = TestServer::start(&["a", "b"]).await;
    let (proxy, me) = start(&server, &["a", "b"]).await;
    let url = proxy.profile_url("a");
    let app = SmallApp::register(&proxy, "Claude Code").await;
    let asking = app.ask(&url);
    let code = me.approve(&asking).await;
    let first = Tokens::from(&app.swap(&proxy, &code, &asking.verifier).await);
    let second = Tokens::from(&app.renew(&proxy, &first).await);
    let unused = me.approve(&app.ask(&url)).await;

    // What happens when it's used, in the right way and in wrong ones.
    let bearer = format!("Bearer {}", second.access);
    let call = json!({ "name": "a__send", "arguments": { "text": "hello" } });
    let headers = [("authorization", &*bearer)];
    let mut replies = vec![
        Proxy::send_to(&url, &headers, "tools/call", call.clone()).await,
        Proxy::send_to(&proxy.profile_url("b"), &headers, "tools/call", call).await,
        Proxy::list_tools(&proxy.profile_url("b"), &first.access).await,
        Proxy::list_tools(&url, &second.renewal).await,
        app.swap(&proxy, &second.access, &asking.verifier).await,
        app.swap(&proxy, &unused, &"v".repeat(43)).await,
        proxy.token(&[("refresh_token", &second.renewal)]).await,
    ];
    assert!(replies[0].worked(), "{replies:?}");
    assert!(replies[1..].iter().all(|it| it.status.is_client_error()));
    proxy.stop_database();
    let failed = tokio::join!(
        Proxy::list_tools(&url, &second.access),
        app.renew(&proxy, &second),
        app.swap(&proxy, &unused, &asking.verifier),
    );
    replies.extend([failed.0, failed.1, failed.2]);
    proxy.start_database().await;

    // The account shows that the server got the login's key, and not the app's access.
    let record = server.record().await;
    assert!(!record.is_empty());
    for request in &record {
        assert_eq!(request.account.as_deref(), Some("a"), "{request:?}");
    }
    let places = [
        ("the database", proxy.stored()),
        ("the logs", proxy.logs()),
        ("the record", format!("{record:?}")),
        ("an answer", format!("{replies:?}")),
    ];
    assert!(places[0].1.contains("Claude Code"));
    assert!(places[1].1.contains("The database didn't answer"));
    let secrets = [
        &code,
        &unused,
        &first.access,
        &first.renewal,
        &second.access,
        &second.renewal,
    ];
    // Whoever has one of them can't tell another one from it.
    let parts: HashSet<_> = [&first, &second]
        .iter()
        .flat_map(|it| [&it.access[..], &it.renewal[..43], &it.renewal[43..]])
        .collect();
    assert_eq!(parts.len(), 5, "only what finds the access is the same");
    for tokens in [&first, &second] {
        assert!(!tokens.access.contains(&tokens.renewal[..43]));
    }
    for (place, text) in places {
        for secret in secrets {
            // Also without the part in front that says what it is.
            let random = &secret[secret.len() - 40..];
            assert!(!text.contains(random), "{place} shows {secret}:\n{text}");
            // The database writes bytes like this.
            let bytes: String = random.bytes().map(|it| format!("{it:02x}")).collect();
            assert!(!text.contains(&bytes), "{place} holds {secret}:\n{text}");
        }
    }
}

/// A question can stay open for long. The answer of an app that I've removed meanwhile does nothing.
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

/// Fails unless this is true in the database.
fn holds(proxy: &Proxy, what: &str) {
    proxy.sql(&format!("do $$ begin assert ({what}); end $$"));
}

/// The backend tidies up when it starts.
#[tokio::test]
async fn only_what_has_ended_is_deleted() {
    let server = TestServer::start(&["a"]).await;
    let (mut proxy, me) = start(&server, &["a"]).await;
    let url = proxy.profile_url("a");
    let (app, first) = SmallApp::signed_in(&proxy, &me, "Codex", &url).await;
    let (claude, other) = SmallApp::signed_in(&proxy, &me, "Claude Code", &url).await;
    let lost = Tokens::from(&app.renew(&proxy, &first).await);
    claude.renew(&proxy, &other).await;

    // The app lost the answer, and asks again much later.
    proxy.wait(DAY * 80);
    proxy.restart().await;
    let again = Tokens::from(&app.renew(&proxy, &first).await);
    assert_eq!(again.access, lost.access);
    assert!(opens(&url, &again.access).await);
    // With what a renewal is made from, everyone who once had an old token could make the new ones.
    app.renew(&proxy, &again).await;
    let salts = "(select count(salt) = 2 and count(distinct salt) = 2 and min(length(salt)) = 32 from app_access)";
    holds(&proxy, salts);

    // The other app is gone by then, and so is what this one had 90 days ago.
    proxy.wait(DAY * 15);
    proxy.restart().await;
    holds(&proxy, "(select count(*) from app_access) = 1");
    holds(&proxy, "(select count(*) from app_tokens) = 2");

    let me = proxy.sign_in(PASSWORD).await.unwrap();
    let id = me.apps("a").await[0]["id"].clone();
    let path = format!("/api/apps/{}", id.as_str().unwrap());
    me.api("DELETE", &path, &Value::Null).await;
    holds(&proxy, "(select count(*) from app_tokens) = 0");
}
