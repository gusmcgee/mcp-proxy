//! Calls through the running proxy when something is down, broken, huge or not allowed.

mod common;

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

/// Input for `seed`: one profile, with logins at these addresses that hold their own account's key.
fn setup(logins: &[(&str, &str)]) -> Value {
    let labels: Vec<_> = logins.iter().map(|(label, _)| label).collect();
    let logins: Vec<_> = logins
        .iter()
        .map(|(label, url)| json!({ "label": label, "url": url, "key": key_of(label) }))
        .collect();
    json!({ "logins": logins, "profiles": [{ "id": PROFILE, "logins": labels, "key": APP_KEY }] })
}

/// Makes these calls at once, and returns each with its answer.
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

/// Repeats a call until it's answered with this status, for at most 10 seconds.
async fn answered_with(proxy: &Proxy, status: u16) -> Reply {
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
    // Nothing ever listened here. The address holds a key, as some do.
    let nowhere = format!("http://127.0.0.1:1/mcp?key={}", key_of("home"));
    let never = Proxy::start_with(&setup(&[("work", &server.url()), ("home", &nowhere)])).await;

    for proxy in [proxy, never] {
        let mut tools = proxy.tools().await;
        tools.sort();
        assert_eq!(tools, ["work__search", "work__send"]);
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
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    let works = proxy.call(&Call::new("work", "send", "before")).await;
    assert!(works.worked(), "{works:?}");
    assert!(proxy.healthy());

    proxy.stop_database();
    // Not 401, because an app would take that as "sign in again".
    answered_with(&proxy, 503).await;
    assert!(!proxy.healthy());

    proxy.start_database().await;
    let works = answered_with(&proxy, 200).await;
    assert!(works.worked(), "{works:?}");
    assert!(proxy.healthy());
}

#[tokio::test]
async fn a_large_message_arrives_unchanged() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;
    let text = "é\"34567".repeat(1_250_000);

    let reply = proxy.call(&Call::new("work", "send", &text)).await;

    // Printing it would help nobody.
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
    // As if the server had dropped this tool since.
    proxy.sql("insert into tools select id, 'gone' from logins where label = 'work'");
    let key = format!("Bearer {APP_KEY}");
    let call = async |name: &str| {
        let parameters = json!({ "name": name, "arguments": {} });
        proxy.send(Some(&key), "tools/call", parameters).await
    };

    let gone = call("work__gone").await;
    assert_eq!(gone.message["error"]["code"], -32602, "{gone:?}");
    // The server's own words. It doesn't know our name for the tool.
    let message = error(&gone);
    assert!(
        message.contains("gone") && !message.contains("work"),
        "{message}"
    );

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

#[tokio::test]
async fn an_app_sees_whose_proxy_it_is() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Proxy::start_with(&setup(&[("work", &server.url())])).await;

    let key = format!("Bearer {APP_KEY}");
    let reply = proxy.send(Some(&key), "server/discover", json!({})).await;

    let result = &reply.message["result"];
    let info = &result["_meta"]["io.modelcontextprotocol/serverInfo"];
    assert_eq!(info["name"], "mcp-proxy", "{reply:?}");
    assert_eq!(result["capabilities"], json!({ "tools": {} }), "{reply:?}");
}

#[tokio::test]
async fn a_name_that_two_logins_share_is_left_out() {
    let server = TestServer::start(&["a_"]).await;
    let dying = TestServer::start(&["a"]).await;
    let proxy = Proxy::start_with(&setup(&[("a_", &server.url()), ("a", &dying.url())])).await;
    assert_eq!(proxy.tools().await.len(), 4);
    let works = proxy.call(&Call::new("a_", "send", "to a_ alone")).await;
    assert!(works.worked(), "{works:?}");

    // `a_` with `send` and `a` with `_send` are the same name. The list of a dead server stays as it was.
    drop(dying);
    proxy.sql("insert into tools select id, '_send' from logins where label = 'a'");

    assert_eq!(proxy.tools().await, ["a___search"]);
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

/// A server that never answers once held up the first calls of every profile, one after another.
#[tokio::test(flavor = "multi_thread")]
async fn a_silent_server_is_asked_once_and_holds_up_nobody_else() {
    let silent = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let silent = format!("http://{}/mcp", silent.local_addr().unwrap());
    let server = TestServer::start(&["work"]).await;
    let setup = setup(&[("work", &server.url()), ("home", &silent)]);
    let proxy = Arc::new(Proxy::start_with(&setup).await);

    let start = Instant::now();
    let calls: Vec<_> = (0..5)
        .map(|number| Call::new("home", "send", &number.to_string()))
        .collect();
    for (_, reply) in all_at_once(&proxy, &calls).await {
        assert!(error(&reply).contains("home"), "{reply:?}");
    }
    assert!(start.elapsed() < Duration::from_secs(20));

    let start = Instant::now();
    let reply = proxy.call(&Call::new("work", "send", "hello")).await;
    assert!(reply.worked(), "{reply:?}");
    assert!(start.elapsed() < Duration::from_secs(5));
}

/// Each call once read the certificates again. On a slow machine, that held up the calls that came a little later for
/// so long that they gave up waiting for the database. Here there are so many that any machine is slow at it.
#[tokio::test(flavor = "multi_thread")]
async fn certificates_dont_hold_up_calls() {
    let server = TestServer::start(&["work"]).await;
    let certificate = rcgen::generate_simple_self_signed([]).unwrap().cert;
    let certificates = certificate.pem().repeat(10_000);
    let setup = setup(&[("work", &server.url())]);
    let proxy = Arc::new(Proxy::start_trusting(&setup, Some(&certificates)).await);
    let calls: Vec<_> = (0..400)
        .map(|number| Call::new("work", "send", &number.to_string()))
        .collect();

    // All in the same instant, they'd be done with the database before the first one connects to the server.
    let mut running = JoinSet::new();
    for call in calls.clone() {
        let proxy = Arc::clone(&proxy);
        running.spawn(async move { proxy.call(&call).await });
        tokio::time::sleep(Duration::from_millis(10)).await;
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

/// Each call either works or is told that it's safe to try again, and that has to be true.
#[tokio::test(flavor = "multi_thread")]
async fn too_many_calls_are_refused_before_they_are_sent() {
    let server = TestServer::start(&["work"]).await;
    let proxy = Arc::new(Proxy::start_with(&setup(&[("work", &server.url())])).await);
    proxy.tools().await;

    let mut sent = Vec::new();
    // The first is read when checking the app's key, the second when looking for the tool.
    for table in ["app_keys", "tools"] {
        // Nobody can read it for a while, so calls pile up as if there were far too many.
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
    // Not even the message may get there, and the test server would record it.
    assert_eq!(other.record().await, []);
}

/// A server that has odd tools, and does to each call what the call's text says.
struct OddServer {
    url: String,
    /// The text of each call.
    calls: Calls,
}

type Calls = Arc<Mutex<Vec<Value>>>;

impl OddServer {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let calls = Arc::default();
        let server = Self::router(&calls);
        tokio::spawn(async { axum::serve(listener, server).await });
        Self { url, calls }
    }

    fn router(calls: &Calls) -> Router {
        Router::new()
            .route("/mcp", post(Self::answer))
            .route("/moved", post(Self::redirect))
            .with_state(Arc::clone(calls))
    }

    async fn redirect(Query(query): Query<HashMap<String, String>>) -> Redirect {
        Redirect::temporary(&query["to"])
    }

    /// With `?unlisted` in its address, it can't list its tools. With `?silent`, it never answers when asked for them.
    async fn answer(
        State(calls): State<Calls>,
        RawQuery(query): RawQuery,
        body: String,
    ) -> Response {
        let message: Value = serde_json::from_str(&body).unwrap();
        let events = [("content-type", "text/event-stream")];
        let mut result = match message["method"].as_str() {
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
                calls.lock().unwrap().push(text.clone());
                match text.as_str().unwrap() {
                    "work" => json!({ "content": [] }),
                    "end without an answer" => return (events, Body::empty()).into_response(),
                    "cut the connection" => {
                        let cut = Err::<String, _>(io::Error::other("cut off"));
                        let body = Body::from_stream(futures_util::stream::iter([cut]));
                        return (events, body).into_response();
                    }
                    "ask for a sign-in" => {
                        return (StatusCode::UNAUTHORIZED, [("www-authenticate", "Bearer")])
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
    let proxy = Proxy::start_with(&setup(&[("work", &server.url)])).await;
    let unknown =
        "The login \"work\" didn't answer, so it isn't known whether the call went through.";
    let failed = "The login \"work\" didn't work.";
    let cases = [
        ("end without an answer", unknown),
        ("cut the connection", unknown),
        ("ask for a sign-in", failed),
    ];

    for (text, expected) in cases {
        let reply = proxy.call(&Call::new("work", "send", text)).await;
        assert_eq!(error(&reply), expected, "{text}");
    }
    // This one didn't fail. The app has to call again with the state.
    let approval = "ask for approval";
    let reply = proxy.call(&Call::new("work", "send", approval)).await;
    let result = json!({ "resultType": "input_required", "requestState": "waiting" });
    assert_eq!(reply.message["result"], result, "{reply:?}");

    let texts = cases.iter().map(|(text, _)| *text).chain([approval]);
    assert_eq!(*server.calls.lock().unwrap(), texts.collect::<Vec<_>>());
}

/// The connections to an `https` server. Those that fail before the first request are skipped.
struct Tls {
    listener: TcpListener,
    /// Holds the certificate for the next connection.
    acceptor: Arc<Mutex<TlsAcceptor>>,
}

impl Tls {
    async fn listen(address: &str, acceptor: TlsAcceptor) -> Self {
        Self {
            listener: TcpListener::bind((address, 0)).await.unwrap(),
            acceptor: Arc::new(Mutex::new(acceptor)),
        }
    }
}

/// Lets a server show this certificate.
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

/// Where a connection came from, which is different for each one, and whether it continued an earlier one's session.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Connection {
    from: SocketAddr,
    continued: bool,
}

impl Listener for Tls {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, SocketAddr) {
        loop {
            let (stream, address) = self.listener.accept().await.unwrap();
            let acceptor = self.acceptor.lock().unwrap().clone();
            if let Ok(stream) = acceptor.accept(stream).await {
                return (stream, address);
            }
        }
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

impl Connected<IncomingStream<'_, Tls>> for Connection {
    fn connect_info(stream: IncomingStream<'_, Tls>) -> Self {
        let handshake = stream.io().get_ref().1.handshake_kind();
        Self {
            from: *stream.remote_addr(),
            continued: handshake == Some(HandshakeKind::Resumed),
        }
    }
}

#[tokio::test]
async fn logins_share_no_connection_and_no_session() {
    let made = rcgen::generate_simple_self_signed(["127.0.0.1".to_owned()]).unwrap();
    let server = Tls::listen("127.0.0.1", showing(&made.cert, &made.signing_key)).await;
    let url = format!(
        "https://127.0.0.1:{}/mcp",
        server.local_addr().unwrap().port()
    );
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

    // One after the other, so that whatever is kept would be used again.
    for login in ["work", "home", "work", "home"] {
        let reply = proxy.call(&Call::new(login, "send", "work")).await;
        assert!(reply.worked(), "{reply:?}");
    }

    let seen = seen.lock().unwrap();
    let keys: HashSet<_> = seen.iter().map(|(_, key)| key).collect();
    assert_eq!(keys.len(), 2, "{seen:?}");
    let connections: HashSet<_> = seen.iter().map(|(connection, _)| connection.from).collect();
    assert_eq!(connections.len(), seen.len(), "{seen:?}");
    assert!(
        !seen.iter().any(|(connection, _)| connection.continued),
        "{seen:?}"
    );
}

/// A certificate authority that nobody knows by itself.
struct Authority {
    issuer: Issuer<'static, KeyPair>,
    /// Its own certificate, as text.
    certificate: String,
}

impl Authority {
    fn new() -> Self {
        let mut parameters = CertificateParams::default();
        parameters.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let key = KeyPair::generate().unwrap();
        let certificate = parameters.self_signed(&key).unwrap().pem();
        let issuer = Issuer::new(parameters, key);
        Self {
            issuer,
            certificate,
        }
    }

    /// Lets a server show a certificate for this host, which ends in this year.
    fn sign(&self, host: &str, year: i32) -> TlsAcceptor {
        let mut parameters = CertificateParams::new([host.to_owned()]).unwrap();
        parameters.not_after = date_time_ymd(year, 1, 1);
        let key = KeyPair::generate().unwrap();
        showing(&parameters.signed_by(&key, &self.issuer).unwrap(), &key)
    }
}

/// It's always the same server, so nothing but its certificate can make the difference.
#[tokio::test]
async fn an_invalid_certificate_gets_nothing() {
    // The dashboard refuses a localhost address.
    let host = outside().to_string();
    let authority = Authority::new();
    let valid = authority.sign(&host, 4000);
    let server = Tls::listen("0.0.0.0", valid.clone()).await;
    let shown = Arc::clone(&server.acceptor);
    let url = format!("https://{host}:{}/mcp", server.local_addr().unwrap().port());
    // What reached the server, and the certificate that it shows from then on.
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let next: Arc<Mutex<Option<TlsAcceptor>>> = Arc::default();
    let note = {
        let (seen, next, shown) = (seen.clone(), next.clone(), shown.clone());
        move |request: Request| {
            let method = request.headers()["mcp-method"].to_str().unwrap();
            seen.lock().unwrap().push(method.to_owned());
            if let Some(next) = next.lock().unwrap().take() {
                *shown.lock().unwrap() = next;
            }
            ready(request)
        }
    };
    let router = OddServer::router(&Arc::default()).layer(map_request(note));
    tokio::spawn(async { axum::serve(server, router).await });
    let proxy =
        Proxy::start_trusting(&setup(&[("work", &url)]), Some(&authority.certificate)).await;
    let me = proxy.signed_in().await;
    let call = Call::new("work", "send", "work");
    let add = async |name: &str| {
        let server = json!({ "url": url, "name": name, "profile": PROFILE });
        me.api("POST", "/api/servers", &server).await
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
    seen.lock().unwrap().clear();
    for (what, certificate) in [
        ("its own authority", showing(&own.cert, &own.signing_key)),
        ("another host", authority.sign("machine.example", 4000)),
        ("expired", authority.sign(&host, 2020)),
    ] {
        *shown.lock().unwrap() = certificate;
        let reply = proxy.call(&call).await;
        assert_eq!(error(&reply), expected, "{what}");
        let refused = add("refused").await;
        assert_eq!(refused.status, 422, "{what}: {refused:?}");
        let reason = refused.message["error"].as_str().unwrap();
        assert!(reason.contains("certificate"), "{what}: {reason}");
        assert_eq!(*seen.lock().unwrap(), [""; 0], "{what}");
    }
    works("after").await;

    // It can also go bad after the first request of a call, which only asks what the server is.
    seen.lock().unwrap().clear();
    *next.lock().unwrap() = Some(authority.sign(&host, 2020));
    let reply = proxy.call(&call).await;
    assert_eq!(error(&reply), expected);
    assert_eq!(*seen.lock().unwrap(), ["server/discover"]);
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

    // Other tools don't get slower.
    let before = server.record().await.len();
    let sent = proxy.call(&Call::new("work", "send", "hello")).await;
    assert!(sent.worked(), "{sent:?}");
    let since = server.record().await.split_off(before);
    let mut methods = since.iter().map(|request| request.method.as_deref());
    assert!(
        methods.all(|method| method != Some("tools/list")),
        "{since:?}"
    );
}

/// The server could do something else than meant if it doesn't check the headers.
#[tokio::test]
async fn a_call_isnt_sent_without_its_headers() {
    let server = OddServer::start().await;
    let [unlisted, silent] = ["unlisted", "silent"].map(|how| format!("{}?{how}", server.url));
    let proxy = Proxy::start_with(&setup(&[("work", &unlisted), ("home", &silent)])).await;
    proxy.sql("insert into tools select id, 'plain', false from logins");
    proxy.sql("insert into tools select id, 'route', true from logins");

    let sent = proxy.call(&Call::new("work", "plain", "work")).await;
    assert!(sent.worked(), "{sent:?}");
    for login in ["work", "home"] {
        let refused = proxy.call(&Call::new(login, "route", "work")).await;
        let expected = format!("The server of the login {login:?} can't be reached.");
        assert_eq!(error(&refused), expected);
    }

    assert_eq!(*server.calls.lock().unwrap(), ["work"]);
}
