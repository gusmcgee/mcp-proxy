use crate::common;

use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, Query, RawQuery, Request, State, connect_info::Connected},
    http::StatusCode,
    middleware::{Next, from_fn_with_state, map_request},
    response::{IntoResponse, Redirect, Response},
    routing::post,
    serve::{IncomingStream, Listener},
};
use common::*;
use futures_util::future::join_all;
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, IsCa, Issuer, KeyPair, date_time_ymd,
};
use rustls::{
    HandshakeKind, ServerConfig, crypto::aws_lc_rs::default_provider, pki_types::PrivateKeyDer,
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    future::{pending, ready},
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, TcpStream},
    task::JoinSet,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};

fn setup(logins: &[(&str, &str)]) -> Value {
    let labels: Vec<_> = logins.iter().map(|(label, _)| label).collect();
    let logins: Vec<_> = logins
        .iter()
        .map(|(label, url)| json!({ "label": label, "url": url, "key": key_of(label) }))
        .collect();
    let profile = json!({ "id": PROFILE, "logins": labels, "key": APP_KEY });
    json!({ "logins": logins, "profiles": [profile] })
}

async fn all_at_once(proxy: &Arc<Proxy>, calls: &[Call]) -> Vec<(Call, Reply)> {
    let mut running = JoinSet::new();
    for call in calls.iter().cloned() {
        let proxy = Arc::clone(proxy);
        running.spawn(async move {
            let reply = proxy.call(&call).await;
            (call, reply)
        });
    }
    running.join_all().await
}

fn error(reply: &Reply) -> &str {
    let message = reply.message["error"]["message"].as_str();
    message.unwrap_or_else(|| panic!("no error: {reply:?}"))
}

async fn repeat_until_status(proxy: &Proxy, status: u16) -> Reply {
    let start = Instant::now();
    loop {
        let reply = proxy.call(&Call::new("work", "send", "again")).await;
        assert!(start.elapsed() < Duration::from_secs(10), "{reply:?}");
        if reply.status == status {
            return reply;
        }
    }
}

#[tokio::test]
async fn a_dead_server_only_loses_its_own_tools() {
    let server = TestServer::start(&["work"]).await;
    let dying = TestServer::start(&["home"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url()), ("home", &dying.url())])).await;
    let mut tools = proxy.tools().await;
    tools.sort();
    assert_eq!(
        tools,
        ["home__search", "home__send", "work__search", "work__send"]
    );
    drop(dying);
    let nowhere = format!("http://127.0.0.1:1/mcp?key={}", key_of("home"));
    let never = Proxy::start_with(&setup(&[("work", &server.url()), ("home", &nowhere)])).await;
    assert_eq!(never.tools().await, ["work__search", "work__send"]);

    for proxy in [proxy, never] {
        let works = proxy.call(&Call::new("work", "send", "hello")).await;
        assert!(works.worked(), "{works:?}");

        let failed = proxy.call(&Call::new("home", "send", "hello")).await;
        let message = error(&failed);
        assert!(
            message.contains("home") && message.contains("can't be reached"),
            "{message}"
        );
        let logs = proxy.logs();
        assert!(logs.contains("\"home\" can't be reached"), "{logs}");
        for text in [&failed.text, &logs] {
            assert!(!text.contains(MARKERS[0]), "{text}");
        }
    }
}

#[tokio::test]
async fn the_database_can_restart() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_on(
        postgres_of_its_own().await,
        &setup(&[("work", &server.url())]),
    )
    .await;
    let works = proxy.call(&Call::new("work", "send", "before")).await;
    assert!(works.worked(), "{works:?}");
    assert!(proxy.healthy());

    proxy.stop_database();
    let try_again_and_not_sign_in_again = 503;
    repeat_until_status(&proxy, try_again_and_not_sign_in_again).await;
    assert!(!proxy.healthy());

    proxy.start_database().await;
    let works = repeat_until_status(&proxy, 200).await;
    assert!(works.worked(), "{works:?}");
    assert!(proxy.healthy());
}

#[tokio::test]
async fn a_large_message_arrives_unchanged() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    let text = "é\"34567".repeat(1_250_000);

    let reply = proxy.call(&Call::new("work", "send", &text)).await;

    let answer = &reply.message["result"]["content"][0]["text"];
    assert!(*answer == format!("work sent {text}"), "{}", reply.status);
    let calls = server.calls().await;
    assert_eq!(calls.len(), 1);
    assert!(calls[0].text.as_ref() == Some(&text));
}

#[tokio::test]
async fn the_servers_own_errors_pass_through() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    proxy.tools().await;
    proxy.sql("insert into tools select id, 'gone' from logins where label = 'work'");
    let key = format!("Bearer {APP_KEY}");
    let call = async |name: &str| {
        let parameters = json!({ "name": name, "arguments": {} });
        proxy.send(Some(&key), "tools/call", parameters).await
    };

    let gone = call("work__gone").await;
    assert_eq!(gone.message["error"]["code"], -32602, "{gone:?}");
    let message = error(&gone);
    let has_our_name = message.contains("work");
    assert!(message.contains("gone") && !has_our_name, "{message}");

    let incomplete = call("work__send").await;
    assert_eq!(
        incomplete.message["result"]["isError"], true,
        "{incomplete:?}"
    );

    let unknown = call("work__nope").await;
    assert_eq!(unknown.message["error"]["code"], -32602, "{unknown:?}");
    assert!(error(&unknown).contains("work__nope"), "{unknown:?}");

    let calls = server.calls().await;
    let tools: Vec<_> = calls.iter().map(|call| call.tool.as_deref()).collect();
    assert_eq!(tools, [Some("gone"), Some("send")]);
}

#[tokio::test]
async fn web_pages_are_refused() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    let works = proxy.call(&Call::new("work", "send", "from an app")).await;
    assert!(works.worked(), "{works:?}");
    let before = server.record().await;

    let key = format!("Bearer {APP_KEY}");
    for header in [("origin", "https://example.com"), ("host", "example.com")] {
        let call = json!({ "name": "work__send", "arguments": { "text": "from a page" } });
        let headers = [("authorization", &*key), header];
        let reply = proxy.send_with(&headers, "tools/call", call).await;
        assert_eq!(reply.status, 403, "{header:?}: {reply:?}");
    }

    assert_eq!(server.record().await, before);
}

fn running_version() -> Value {
    json!({ "name": "mcp-trunk", "title": "MCP Trunk", "version": env!("CARGO_PKG_VERSION") })
}

#[tokio::test]
async fn an_app_sees_which_version_of_the_proxy_it_uses() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;

    let key = format!("Bearer {APP_KEY}");
    let reply = proxy.send(Some(&key), "server/discover", json!({})).await;

    let result = &reply.message["result"];
    let info = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
    assert_eq!(*info, running_version(), "{reply:?}");
    assert_eq!(result["capabilities"], json!({ "tools": {} }), "{reply:?}");
}

#[tokio::test]
async fn new_apps_use_the_old_version_while_a_profile_has_an_old_server() {
    let new = TestServer::start(&["work"]).await;
    let old = TestServer::old(&["home"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &new.url()), ("home", &old.url())])).await;
    proxy.tools().await;
    let key = format!("Bearer {APP_KEY}");
    let discover = async || proxy.send(Some(&key), "server/discover", json!({})).await;

    let refused = discover().await;
    assert_eq!(refused.status, 404, "{refused:?}");
    assert_eq!(refused.message["error"]["code"], -32601, "{refused:?}");
    for login in ["work", "home"] {
        let reply = proxy.call(&Call::new(login, "search", login)).await;
        assert!(reply.worked(), "{reply:?}");
    }
    let unasked = proxy.call(&Call::new("home", "delete", "unasked")).await;
    assert!(unasked.text.contains("did not declare"), "{unasked:?}");
    assert_eq!(old.deleted().await, [""; 0]);

    let me = proxy.signed_in().await;
    let logins = me.api("GET", "/api/logins", &Value::Null).await;
    let mut logins = logins.message.as_array().unwrap().iter();
    let work = &logins.find(|login| login["name"] == "work").unwrap()["id"];
    let path = format!("/api/profiles/{PROFILE}/logins");
    let left = me.api("PUT", &path, &json!({ "logins": [work] })).await;
    assert_eq!(left.status, 200, "{left:?}");
    let found = discover().await;
    assert!(found.message["result"].is_object(), "{found:?}");
}

#[tokio::test]
async fn a_server_sees_which_version_of_the_proxy_calls_it() {
    let seen: Texts = Arc::default();
    let knows_no_method = async |State(seen): State<Texts>, Json(message): Json<Value>| {
        let error = json!({ "code": -32601, "message": "Method not found" });
        let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "error": error });
        seen.lock().unwrap().push(message);
        Json(answer)
    };
    let router = Router::new()
        .route("/mcp", post(knows_no_method))
        .with_state(Arc::clone(&seen));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async { axum::serve(listener, router).await });

    let proxy = Proxy::start_with(&setup(&[("work", &url)])).await;
    assert_eq!(proxy.tools().await, [""; 0]);

    let seen = seen.lock().unwrap();
    let sent = |method| seen.iter().find(|message| message["method"] == method);
    let new = &sent("server/discover").unwrap()["params"]["_meta"];
    assert_eq!(
        new["io.modelcontextprotocol/clientInfo"],
        running_version(),
        "{seen:?}"
    );
    let old = &sent("initialize").unwrap()["params"];
    assert_eq!(old["clientInfo"], running_version(), "{seen:?}");
}

#[tokio::test]
async fn a_name_that_two_logins_share_is_left_out() {
    let server = TestServer::start(&["a_"]).await;
    let dying = TestServer::start(&["a"]).await;
    let proxy = Proxy::start_with(&setup(&[("a_", &server.url()), ("a", &dying.url())])).await;
    assert_eq!(proxy.tools().await.len(), 4);
    let works = proxy.call(&Call::new("a_", "send", "to a_ alone")).await;
    assert!(works.worked(), "{works:?}");

    drop(dying);
    proxy.sql("insert into tools select id, '_send' from logins where label = 'a'");

    let listed_before_it_died = ["a__search", "a__send"];
    assert_eq!(
        proxy.tools().await,
        [&listed_before_it_died[..], &["a___search"]].concat()
    );
    let before = server.record().await;
    let refused = proxy.call(&Call::new("a_", "send", "to whom?")).await;
    assert_eq!(refused.message["error"]["code"], -32602, "{refused:?}");
    assert_eq!(server.record().await, before);
}

#[tokio::test(flavor = "multi_thread")]
async fn first_calls_read_each_list_once() {
    let server = TestServer::start(&["work", "home"]).await;
    let logins = [("work", &*server.url()), ("home", &*server.url())];
    let proxy = Arc::new(Proxy::start_with(&setup(&logins)).await);

    let mut running = JoinSet::new();
    for number in 0..100 {
        let proxy = proxy.clone();
        let login = if number % 2 == 0 { "work" } else { "home" };
        let call = Call::new(login, "send", &number.to_string());
        running.spawn(async move { proxy.call(&call).await });
    }
    for reply in running.join_all().await {
        assert!(reply.worked(), "{reply:?}");
    }

    let record = server.record().await;
    for login in ["work", "home"] {
        let lists = record.iter().filter(|request| {
            request.account.as_deref() == Some(login)
                && request.method.as_deref() == Some("tools/list")
        });
        assert_eq!(lists.count(), 1, "{login}");
    }
}

async fn lists_read_from(server: &TestServer) -> usize {
    let record = server.record().await;
    let methods = record.iter().filter_map(|it| it.method.as_deref());
    methods.filter(|method| *method == "tools/list").count()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_old_list_is_read_again_once_while_apps_get_the_last_one() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Arc::new(Proxy::start_with(&setup(&[("work", &server.url())])).await);
    let known = ["work__search", "work__send"];
    assert_eq!(proxy.tools().await, known);
    let search = Call::new("work", "search", "in between");

    let clock_was_wrong_and_went_back = -3600;
    for (already_read, later) in [(1, 61), (2, clock_was_wrong_and_went_back)] {
        for _ in 0..3 {
            assert_eq!(proxy.tools().await, known);
        }
        assert!(proxy.call(&search).await.worked());
        assert_eq!(lists_read_from(&server).await, already_read);

        proxy.wait(later);
        let mut asking = JoinSet::new();
        for _ in 0..20 {
            let proxy = Arc::clone(&proxy);
            asking.spawn(async move { proxy.tools().await });
        }
        for tools in asking.join_all().await {
            assert_eq!(tools, known);
        }
        wait_for("The new list", async || {
            (lists_read_from(&server).await > already_read).then_some(())
        })
        .await;
    }
    assert!(proxy.call(&search).await.worked());
    assert_eq!(lists_read_from(&server).await, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn apps_that_start_together_all_get_the_tools_of_a_new_server() {
    let servers = [
        TestServer::start(&["home"]).await,
        TestServer::start(&["work"]).await,
    ];
    for server in &servers {
        server.answer_after(Duration::from_millis(300)).await;
    }
    let logins = [("home", &*servers[0].url()), ("work", &*servers[1].url())];
    let proxy = Proxy::start_with(&setup(&logins)).await;
    for tools in join_all((0..3).map(|_| proxy.tools())).await {
        let expected = ["home__search", "home__send", "work__search", "work__send"];
        assert_eq!(tools, expected);
    }
    for server in &servers {
        assert_eq!(lists_read_from(server).await, 1);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_never_answered_holds_up_only_the_first_requests() {
    let good = TestServer::start(&["good"]).await;
    let silent = TestServer::start(&["silent", "quiet"]).await;
    silent.stop_answering().await;
    let logins = [
        ("good", &*good.url()),
        ("quiet", &*silent.url()),
        ("silent", &*silent.url()),
    ];
    let proxy = Arc::new(Proxy::start_with(&setup(&logins)).await);
    let known = ["good__search", "good__send"];
    let first = tokio::spawn({
        let proxy = Arc::clone(&proxy);
        async move { proxy.tools().await }
    });
    wait_for("The first request", async || {
        (!silent.record().await.is_empty()).then_some(())
    })
    .await;

    let start = Instant::now();
    let works = wait_for("The other server's list", async || {
        let reply = proxy.call(&Call::new("good", "send", "hello")).await;
        reply.worked().then_some(())
    });
    works.await;
    let mistyped = proxy.call(&Call::new("good", "sned", "hello")).await;
    assert_eq!(
        error(&mistyped),
        "No single login has a tool called \"good__sned\"."
    );
    let time = start.elapsed();
    assert!(time < Duration::from_secs(3), "it took {time:?}");

    let start = Instant::now();
    assert_eq!(proxy.tools().await, known);
    let time = start.elapsed();
    let two_seconds = Duration::from_millis(1900)..Duration::from_secs(4);
    assert!(two_seconds.contains(&time), "it took {time:?}");
    assert!(!first.is_finished());
    assert_eq!(first.await.unwrap(), known);

    proxy.wait(61);
    for _ in 0..2 {
        let start = Instant::now();
        assert_eq!(proxy.tools().await, known);
        let time = start.elapsed();
        assert!(time < two_seconds.start, "it took {time:?}");
    }

    silent.answer_again().await;
    proxy.wait(61);
    let all = [
        known,
        ["quiet__search", "quiet__send"],
        ["silent__search", "silent__send"],
    ];
    wait_for("The list that was missing", async || {
        let tools = proxy.tools().await;
        (tools == all.concat()).then_some(())
    })
    .await;
}

#[tokio::test]
async fn only_a_tool_that_is_off_is_refused_before_the_first_list() {
    let server = TestServer::start(&["work"]).await;
    let login = json!({ "label": "work", "url": server.url(), "key": key_of("work") });
    let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;
    let saved_by_a_version_without_switches =
        "insert into tools (login_id, name) select id, unnest(array['search', 'send']) from logins";
    proxy.sql(saved_by_a_version_without_switches);

    let send = Call::new("work", "send", "hello");
    let works = proxy.call(&send).await;
    assert!(works.worked(), "{works:?}");
    proxy.turn_off(PROFILE, "work", "send");
    let refused = proxy.call(&send).await;
    let expected = format!(
        "The tool \"send\" of the login \"work\" is switched off in this profile. \
         It can be switched on in the dashboard, at {}.",
        proxy.dashboard()
    );
    assert_eq!(error(&refused), expected);
}

#[tokio::test]
async fn an_app_is_told_the_logins_of_its_profile_and_their_notes() {
    let labels: Vec<_> = (0..300).map(|number| format!("{number:0>16}")).collect();
    let many: Vec<_> = labels.iter().map(|it| &**it).collect();
    let login =
        |label: &&str| json!({ "label": label, "url": "http://127.0.0.1:1/mcp", "key": "" });
    let logins = many.iter().chain(&["work", "home", "other"]).map(login);
    let profile =
        |id: &str, logins: &[&str]| json!({ "id": id, "logins": logins, "key": key_of(id) });
    let setup = json!({
        "logins": logins.collect::<Vec<_>>(),
        "profiles": [
            profile("none", &[]),
            profile("two", &["work", "home"]),
            profile("long notes", &many[..12]),
            profile("no room for long notes", &many[..60]),
            profile("no room for names", &many),
        ],
    });
    let proxy = Proxy::start_with(&setup).await;
    let note = "ü".repeat(200);
    proxy.sql(&format!("update logins set note = '{note}'"));
    proxy.sql("update logins set note = 'Ask first' where label in ('work', '0000000000000003')");
    proxy.sql("update logins set note = '' where label = 'home'");
    let told = async |id: &str| {
        let url = proxy.profile_url(&id.replace(' ', "%20"));
        let key = format!("Bearer {}", key_of(id));
        let headers = [("authorization", &*key)];
        let new = Proxy::send_to(&url, &headers, "server/discover", json!({})).await;
        let old = old_app::OldApp::open_at(&url, &key_of(id)).await;
        let new = new.message["result"]["instructions"].clone();
        assert_eq!(new, old.started["result"]["instructions"]);
        new.as_str().map(str::to_owned)
    };
    let intro = "Every tool's name starts with the login that it uses. \
                 The logins here, with the account and the user's note if there is one:";

    assert_eq!(told("none").await, None);
    let two = format!("{intro}\n- home\n- work: Ask first");
    assert_eq!(told("two").await, Some(two));

    let claude_code_cuts_at = 2048;
    let fits = async |id: &str| {
        let text = told(id).await.unwrap();
        assert!(text.len() <= claude_code_cuts_at, "{}", text.len());
        let lines = text.strip_prefix(intro).unwrap().trim_start();
        let lines: Vec<_> = lines.lines().map(str::to_owned).collect();
        (lines, claude_code_cuts_at - text.len())
    };
    let (lines, left) = fits("long notes").await;
    let longest = lines[0].chars().filter(|letter| *letter == 'ü').count();
    let shortened = "ü".repeat(longest);
    for (line, label) in lines.iter().zip(&labels[..12]) {
        match line.strip_prefix(&format!("- {label}: ")).unwrap() {
            "Ask first" => assert_eq!(label, &labels[3]),
            cut => assert_eq!(cut, format!("{shortened}…")),
        }
    }
    assert_eq!(lines.len(), 12);
    let one_letter_more_in_each = 11 * "ü".len();
    assert!(left < one_letter_more_in_each, "{left}");

    let (lines, _) = fits("no room for long notes").await;
    let expected = labels[..60].iter().map(|label| match &**label {
        "0000000000000003" => format!("- {label}: Ask first"),
        _ => format!("- {label}"),
    });
    assert_eq!(lines, expected.collect::<Vec<_>>());

    let (mut lines, left) = fits("no room for names").await;
    let more = lines.pop().unwrap();
    let shown: Vec<_> = labels[..lines.len()]
        .iter()
        .map(|it| format!("- {it}"))
        .collect();
    assert_eq!(lines, shown);
    assert_eq!(more, format!("- and {} more", 300 - shown.len()));
    assert!(left < "\n- ".len() + labels[0].len(), "{left}");
}

#[tokio::test(flavor = "multi_thread")]
async fn certificates_dont_hold_up_calls() {
    let server = TestServer::start(&["work"]).await;
    let certificate = rcgen::generate_simple_self_signed([]).unwrap().cert;
    let slow_to_read = certificate.pem().repeat(10_000);
    let setup = setup(&[("work", &server.url())]);
    let proxy = Arc::new(Proxy::start_trusting(&setup, Some(&slow_to_read)).await);
    let calls: Vec<_> = (0..400)
        .map(|number| Call::new("work", "send", &number.to_string()))
        .collect();

    let so_that_some_start_while_others_connect = Duration::from_millis(10);
    let mut running = JoinSet::new();
    for call in calls.clone() {
        let proxy = Arc::clone(&proxy);
        running.spawn(async move { proxy.call(&call).await });
        tokio::time::sleep(so_that_some_start_while_others_connect).await;
    }
    for reply in running.join_all().await {
        assert!(reply.worked(), "{reply:?}");
    }

    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);
}

#[tokio::test]
#[should_panic(expected = "the system's certificates can't be used")]
async fn it_doesnt_start_without_certificates() {
    Proxy::start_trusting(&setup(&[]), Some("")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn too_many_calls_are_refused_before_they_are_sent() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Arc::new(Proxy::start_with(&setup(&[("work", &server.url())])).await);
    proxy.tools().await;

    let mut sent = Vec::new();
    let [checks_the_key, finds_the_tool] = ["app_keys", "tools"];
    for table in [checks_the_key, finds_the_tool] {
        let blocked = proxy.block(table, Duration::from_secs(8));
        let calls: Vec<_> = (0..50)
            .map(|number| Call::new("work", "send", &format!("{table} {number}")))
            .collect();

        let (worked, refused): (Vec<_>, Vec<_>) = all_at_once(&proxy, &calls)
            .await
            .into_iter()
            .partition(|(_, reply)| reply.worked());

        blocked.join().unwrap();
        assert!(!worked.is_empty() && !refused.is_empty(), "{worked:?}");
        for (_, reply) in refused {
            let message = "No tool was called, so it's safe to try again.";
            assert!(reply.text.contains(message), "{reply:?}");
        }
        sent.extend(worked.into_iter().map(|(call, _)| call));
    }

    assert_eq!(mistakes(&sent, &server.calls().await), [""; 0]);
}

#[tokio::test]
async fn a_moved_server_is_followed_but_not_to_another_one() {
    let server = OddServer::start().await;
    let other = TestServer::start(&["away"]).await;
    let moved = server.url.replace("/mcp", "/moved?to=/mcp");
    let away = server
        .url
        .replace("/mcp", &format!("/moved?to={}", other.url()));
    let proxy = Proxy::start_with(&setup(&[("moved", &moved), ("away", &away)])).await;

    assert_eq!(proxy.tools().await, ["moved__send"]);
    assert_eq!(other.record().await, [], "the message got there");
}

struct OddServer {
    url: String,
    texts: Texts,
}

type Texts = Arc<Mutex<Vec<Value>>>;

impl OddServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let url = format!("http://{}:{port}/mcp", outside());
        let texts = Arc::default();
        let server = Self::router(&texts);
        tokio::spawn(async { axum::serve(listener, server).await });
        Self { url, texts }
    }

    fn router(texts: &Texts) -> Router {
        Router::new()
            .route("/mcp", post(Self::answer))
            .route("/moved", post(Self::redirect))
            .with_state(Arc::clone(texts))
    }

    async fn redirect(Query(query): Query<HashMap<String, String>>) -> Redirect {
        Redirect::temporary(&query["to"])
    }

    async fn answer(
        State(texts): State<Texts>,
        RawQuery(query): RawQuery,
        body: String,
    ) -> Response {
        let message: Value = serde_json::from_str(&body).unwrap();
        let events = [("content-type", "text/event-stream")];
        let mut result = match message["method"].as_str() {
            Some("server/discover") if query.as_deref() == Some("old") => {
                let error = json!({ "code": -32601, "message": "Method not found" });
                return Json(json!({ "jsonrpc": "2.0", "id": message["id"], "error": error }))
                    .into_response();
            }
            Some("initialize") => {
                let result = json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "odd", "version": "1.0.0" },
                });
                let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "result": result });
                return ([("mcp-session-id", "session")], Json(answer)).into_response();
            }
            Some("notifications/initialized") => return StatusCode::ACCEPTED.into_response(),
            Some("server/discover") => json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            Some("tools/list") if query.as_deref() == Some("unlisted") => {
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
            Some("tools/list") if query.as_deref() == Some("silent") => pending().await,
            Some("tools/list") => {
                let names = ["send", "send", "zero\0"];
                let tools =
                    names.map(|name| json!({ "name": name, "inputSchema": { "type": "object" } }));
                json!({ "tools": tools })
            }
            _ => {
                let text = message["params"]["arguments"]["text"].clone();
                texts.lock().unwrap().push(text.clone());
                match text.as_str().unwrap() {
                    "work" => json!({ "content": [] }),
                    "end without an answer" => return (events, Body::empty()).into_response(),
                    "cut the connection" => {
                        let cut = Err::<String, _>(io::Error::other("cut off"));
                        let body = Body::from_stream(futures_util::stream::iter([cut]));
                        return (events, body).into_response();
                    }
                    "answer 502" => return StatusCode::BAD_GATEWAY.into_response(),
                    "answer 504" => return StatusCode::GATEWAY_TIMEOUT.into_response(),
                    "ask for a sign-in" => {
                        return (StatusCode::UNAUTHORIZED, [("www-authenticate", "Bearer")])
                            .into_response();
                    }
                    "end the session" => return StatusCode::NOT_FOUND.into_response(),
                    "repeat the key" => {
                        return (StatusCode::NOT_FOUND, key_of("work")).into_response();
                    }
                    "refuse without an ID" => {
                        let error = json!({ "code": -32600, "message": "Not today." });
                        return Json(json!({ "jsonrpc": "2.0", "id": null, "error": error }))
                            .into_response();
                    }
                    "ask for approval" => json!({
                        "resultType": "input_required",
                        "requestState": "waiting",
                    }),
                    other => panic!("nobody taught it to {other}"),
                }
            }
        };
        let kind = result["resultType"].as_str().unwrap_or("complete");
        result["resultType"] = json!(kind);
        Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })).into_response()
    }
}

#[tokio::test]
async fn a_failed_call_is_explained_and_not_repeated() {
    let server = OddServer::start().await;
    let on_localhost = server.url.replace(&outside().to_string(), "localhost");
    let logins = [("work", &*server.url), ("here", &*on_localhost)];
    let proxy = Proxy::start_with(&setup(&logins)).await;
    let unanswered = "The login \"work\" lost the connection to its server before the answer came, \
                      so it isn't known whether the call went through.";
    let failed = "The login \"work\" got an error from its server instead of an answer (502), \
                  so it isn't known whether the call went through.";
    let failed_without_a_status = failed.replace(" (502)", "");
    let unusable = "The login \"work\" got an answer from its server that can't be used, \
                    so it isn't known whether the call went through.";
    let refused = "The server of the login \"work\" refuses its key.";
    let cases = [
        ("end without an answer", unanswered),
        ("cut the connection", unanswered),
        ("answer 502", failed),
        ("answer 504", unanswered),
        ("ask for a sign-in", refused),
        ("repeat the key", unusable),
        ("refuse without an ID", &failed_without_a_status),
    ];

    for (text, expected) in cases {
        for (login, _) in logins {
            let reply = proxy.call(&Call::new(login, "send", text)).await;
            let expected = expected.replace("\"work\"", &format!("{login:?}"));
            assert!(error(&reply).starts_with(&expected), "{text}: {reply:?}");
            assert!(!reply.text.contains(MARKERS[0]), "{text}: {reply:?}");
        }
    }
    let logs = proxy.logs();
    assert!(
        logs.contains(unanswered) && !logs.contains(MARKERS[0]),
        "{logs}"
    );
    let approval = "ask for approval";
    let reply = proxy.call(&Call::new("work", "send", approval)).await;
    let result = &reply.message["result"];
    assert_eq!(result["resultType"], "input_required", "{reply:?}");

    let twice = cases.iter().flat_map(|(text, _)| [*text; 2]);
    let texts = twice.chain([approval]);
    assert_eq!(*server.texts.lock().unwrap(), texts.collect::<Vec<_>>());
}

#[tokio::test]
async fn a_call_isnt_repeated_when_the_server_has_ended_the_session() {
    let server = OddServer::start().await;
    let old = format!("{}?old", server.url);
    let proxy = Proxy::start_with(&setup(&[("work", &old)])).await;
    let works = proxy.call(&Call::new("work", "send", "work")).await;
    assert!(works.worked(), "{works:?}");

    let ended = proxy
        .call(&Call::new("work", "send", "end the session"))
        .await;

    let expected = "The login \"work\" got an answer from its server that can't be used, \
                    so it isn't known whether the call went through.";
    assert!(error(&ended).starts_with(expected), "{ended:?}");
    assert_eq!(*server.texts.lock().unwrap(), ["work", "end the session"]);
}

struct TlsListener {
    listener: TcpListener,
    next_certificate: Arc<Mutex<TlsAcceptor>>,
}

impl TlsListener {
    async fn listen(address: &str, acceptor: TlsAcceptor) -> Self {
        Self {
            listener: TcpListener::bind((address, 0)).await.unwrap(),
            next_certificate: Arc::new(Mutex::new(acceptor)),
        }
    }
}

fn showing(certificate: &Certificate, key: &KeyPair) -> TlsAcceptor {
    let key = PrivateKeyDer::try_from(key.serialize_der()).unwrap();
    let config = ServerConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.der().clone()], key)
        .unwrap();
    Arc::new(config).into()
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Connection {
    unique_source: SocketAddr,
    resumes_a_session: bool,
}

impl Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, SocketAddr) {
        loop {
            let (stream, address) = self.listener.accept().await.unwrap();
            let acceptor = self.next_certificate.lock().unwrap().clone();
            if let Ok(stream) = acceptor.accept(stream).await {
                return (stream, address);
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

impl Connected<IncomingStream<'_, TlsListener>> for Connection {
    fn connect_info(stream: IncomingStream<'_, TlsListener>) -> Self {
        let handshake = stream.io().get_ref().1.handshake_kind();
        Self {
            unique_source: *stream.remote_addr(),
            resumes_a_session: handshake == Some(HandshakeKind::Resumed),
        }
    }
}

#[tokio::test]
async fn logins_share_no_connection_and_no_session() {
    let outside = outside().to_string();
    let made = rcgen::generate_simple_self_signed([outside.clone()]).unwrap();
    let server = TlsListener::listen(&outside, showing(&made.cert, &made.signing_key)).await;
    let url = format!("https://{}/mcp", server.local_addr().unwrap());
    let seen: Arc<Mutex<HashSet<(Connection, String)>>> = Arc::default();
    let note = async |State(seen): State<Arc<Mutex<HashSet<_>>>>,
                      ConnectInfo(connection): ConnectInfo<Connection>,
                      request: Request,
                      next: Next| {
        let key = request.headers()["authorization"].to_str().unwrap();
        seen.lock().unwrap().insert((connection, key.to_owned()));
        next.run(request).await
    };
    let router = OddServer::router(&Arc::default())
        .layer(from_fn_with_state(Arc::clone(&seen), note))
        .into_make_service_with_connect_info::<Connection>();
    tokio::spawn(async { axum::serve(server, router).await });
    let setup = setup(&[("work", &url), ("home", &url)]);
    let proxy = Proxy::start_trusting(&setup, Some(&made.cert.pem())).await;

    let one_after_another = ["work", "home", "work", "home"];
    for login in one_after_another {
        let reply = proxy.call(&Call::new(login, "send", "work")).await;
        assert!(reply.worked(), "{reply:?}");
    }

    let seen = seen.lock().unwrap();
    let keys: HashSet<_> = seen.iter().map(|(_, key)| key).collect();
    assert_eq!(keys.len(), 2, "{seen:?}");
    let connections: HashSet<_> = seen
        .iter()
        .map(|(connection, _)| connection.unique_source)
        .collect();
    assert_eq!(connections.len(), seen.len(), "{seen:?}");
    assert!(
        !seen
            .iter()
            .any(|(connection, _)| connection.resumes_a_session),
        "{seen:?}"
    );
}

struct Authority {
    issuer: Issuer<'static, KeyPair>,
    own_certificate: String,
}

impl Authority {
    fn new() -> Self {
        let mut parameters = CertificateParams::default();
        parameters.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let own_certificate = parameters.self_signed(&key).unwrap().pem();
        let issuer = Issuer::new(parameters, key);
        Self {
            issuer,
            own_certificate,
        }
    }

    fn sign(&self, host: &str, last_year: i32) -> TlsAcceptor {
        let mut parameters = CertificateParams::new([host.to_owned()]).unwrap();
        parameters.not_after = date_time_ymd(last_year, 1, 1);
        let key = KeyPair::generate().unwrap();
        showing(&parameters.signed_by(&key, &self.issuer).unwrap(), &key)
    }
}

#[tokio::test]
async fn an_invalid_certificate_gets_nothing() {
    let host = outside().to_string();
    let authority = Authority::new();
    let valid = authority.sign(&host, 4000);
    let server = TlsListener::listen("0.0.0.0", valid.clone()).await;
    let shown = Arc::clone(&server.next_certificate);
    let url = format!("https://{host}:{}/mcp", server.local_addr().unwrap().port());
    let seen_methods: Arc<Mutex<Vec<String>>> = Arc::default();
    let shown_after_a_request: Arc<Mutex<Option<TlsAcceptor>>> = Arc::default();
    let note = {
        let seen_methods = seen_methods.clone();
        let shown_after_a_request = shown_after_a_request.clone();
        let shown = shown.clone();
        move |request: Request| {
            let method = request.headers()["mcp-method"].to_str().unwrap();
            seen_methods.lock().unwrap().push(method.to_owned());
            if let Some(next) = shown_after_a_request.lock().unwrap().take() {
                *shown.lock().unwrap() = next;
            }
            ready(request)
        }
    };
    let router = OddServer::router(&Arc::default()).layer(map_request(note));
    tokio::spawn(async { axum::serve(server, router).await });
    let proxy =
        Proxy::start_trusting(&setup(&[("work", &url)]), Some(&authority.own_certificate)).await;
    let me = proxy.signed_in().await;
    let call = Call::new("work", "send", "work");
    let add = async |name: &str| {
        let server = json!({ "url": url, "name": name, "note": "", "profiles": [PROFILE] });
        me.api("POST", "/api/logins", &server).await
    };
    let works = async |name: &str| {
        *shown.lock().unwrap() = valid.clone();
        let reply = proxy.call(&call).await;
        assert!(reply.worked(), "{reply:?}");
        let added = add(name).await;
        assert_eq!(added.status, 201, "{added:?}");
        let reply = proxy.call(&Call::new(name, "send", "work")).await;
        assert!(reply.worked(), "{reply:?}");
    };
    let expected =
        "The certificate of the login \"work\"'s server isn't valid, so nothing was sent to it.";

    let own = rcgen::generate_simple_self_signed([host.clone()]).unwrap();

    works("before").await;
    seen_methods.lock().unwrap().clear();
    for (what, certificate) in [
        ("its own authority", showing(&own.cert, &own.signing_key)),
        ("another host", authority.sign("machine.example", 4000)),
        ("expired", authority.sign(&host, 2020)),
    ] {
        *shown.lock().unwrap() = certificate;
        let reply = proxy.call(&call).await;
        assert!(error(&reply).starts_with(expected), "{what}: {reply:?}");
        let refused = add("refused").await;
        assert_eq!(refused.status, 422, "{what}: {refused:?}");
        let reason = refused.message["error"].as_str().unwrap();
        assert!(reason.contains("certificate"), "{what}: {reason}");
        assert_eq!(*seen_methods.lock().unwrap(), [""; 0], "{what}");
    }
    works("after").await;

    seen_methods.lock().unwrap().clear();
    *shown_after_a_request.lock().unwrap() = Some(authority.sign(&host, 2020));
    let reply = proxy.call(&call).await;
    assert!(error(&reply).starts_with(expected), "{reply:?}");
    assert_eq!(*seen_methods.lock().unwrap(), ["server/discover"]);
}

#[tokio::test]
async fn only_tools_that_can_be_called_are_shown() {
    let server = OddServer::start().await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url)])).await;

    assert_eq!(proxy.tools().await, ["work__send"]);
}

#[tokio::test]
async fn parameters_are_repeated_as_headers() {
    let server = TestServer::routing().await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    let app = format!("Bearer {APP_KEY}");
    let regions = ["eu", "zürich"];

    for region in regions {
        let arguments = json!({ "text": region, "region": region });
        let call = json!({ "name": "work__route", "arguments": arguments });
        let reply = proxy.send(Some(&app), "tools/call", call).await;
        assert!(reply.worked(), "{reply:?}");
        let expected = format!("work sent {region} to {region}");
        assert!(reply.text.contains(&expected), "{reply:?}");
    }
    let calls = regions.map(|region| Call::new("work", "route", region));
    assert_eq!(mistakes(&calls, &server.calls().await), [""; 0]);

    let before = server.record().await.len();
    let sent = proxy.call(&Call::new("work", "send", "hello")).await;
    assert!(sent.worked(), "{sent:?}");
    let since = server.record().await.split_off(before);
    let mut methods = since.iter().map(|request| request.method.as_deref());
    assert!(
        methods.all(|method| method != Some("tools/list")),
        "other tools got slower: {since:?}"
    );
}

#[tokio::test]
async fn a_call_isnt_sent_without_its_headers() {
    let server = OddServer::start().await;
    let [unlisted, silent] = ["unlisted", "silent"].map(|how| format!("{}?{how}", server.url));
    let proxy = Proxy::start_with(&setup(&[("work", &unlisted), ("home", &silent)])).await;
    proxy.sql("insert into tools select id, 'plain', false from logins");
    proxy.sql("insert into tools select id, 'route', true from logins");

    let sent = proxy.call(&Call::new("work", "plain", "work")).await;
    assert!(sent.worked(), "{sent:?}");
    for (login, why) in [
        ("work", "answers with an error (500)"),
        ("home", "can't be reached"),
    ] {
        let refused = proxy.call(&Call::new(login, "route", "work")).await;
        let expected = format!("The server of the login {login:?} {why}.");
        assert!(error(&refused).starts_with(&expected), "{refused:?}");
    }

    assert_eq!(*server.texts.lock().unwrap(), ["work"]);
}
