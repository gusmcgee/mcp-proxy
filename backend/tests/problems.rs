use crate::common;

use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use common::*;
use futures_util::stream;
use serde_json::{Value, json};
use std::{
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::SeqCst},
    },
};
use tokio::{net::TcpListener, sync::Semaphore};

struct Mood {
    calls: &'static str,
    everything_else: &'static str,
}

#[derive(Clone)]
pub(crate) struct MoodyServer {
    url: String,
    held: Arc<Semaphore>,
    let_go: Arc<Semaphore>,
    for_work: Arc<Mutex<Mood>>,
    lists_refused: Arc<AtomicUsize>,
}

impl MoodyServer {
    pub async fn start() -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = Self {
            url: format!("http://{}:{port}/mcp", outside()),
            held: Arc::new(Semaphore::new(0)),
            let_go: Arc::new(Semaphore::new(0)),
            for_work: Arc::new(Mutex::new(Mood {
                calls: "works",
                everything_else: "works",
            })),
            lists_refused: Arc::default(),
        };
        let router = Router::new()
            .fallback(Self::answer)
            .with_state(server.clone());
        tokio::spawn(async { axum::serve(listener, router).await });
        server
    }

    pub fn set(&self, calls: &'static str, everything_else: &'static str) {
        let mut mood = self.for_work.lock().unwrap();
        mood.calls = calls;
        mood.everything_else = everything_else;
    }

    async fn answer(
        State(server): State<Self>,
        kind: Method,
        headers: HeaderMap,
        body: String,
    ) -> Response {
        let message: Value = serde_json::from_str(&body).unwrap_or_default();
        let method = message["method"].as_str().unwrap_or_default();
        let is_work = headers["authorization"] == format!("Bearer {}", key_of("work"));
        let mut mood = "works";
        if is_work {
            let work = server.for_work.lock().unwrap();
            mood = if method == "tools/call" || kind == Method::GET {
                work.calls
            } else {
                work.everything_else
            };
        }
        if let Some(afterwards) = mood.strip_suffix(" late") {
            server.held.add_permits(1);
            server.let_go.acquire().await.unwrap().forget();
            mood = afterwards;
        }
        let events = [("content-type", "text/event-stream")];
        let challenge = |more: &str| [("www-authenticate", format!("Bearer {more}"))];
        match mood {
            "works" => {}
            "refuses" => {
                if method != "tools/call" {
                    server.lists_refused.fetch_add(1, SeqCst);
                }
                return (StatusCode::UNAUTHORIZED, challenge("")).into_response();
            }
            "refuses with 401 only" => return StatusCode::UNAUTHORIZED.into_response(),
            "refuses with 403 only" => return StatusCode::FORBIDDEN.into_response(),
            "wants more access" => {
                let more = challenge(r#"error="insufficient_scope", scope="send""#);
                return (StatusCode::FORBIDDEN, more).into_response();
            }
            "refuses in German" | "forbids in German" => {
                let status = match mood {
                    "refuses in German" => StatusCode::UNAUTHORIZED,
                    _ => StatusCode::FORBIDDEN,
                };
                let why = HeaderValue::from_bytes(b"Bearer error_description=\"ung\xfcltig\"");
                return (status, [("www-authenticate", why.unwrap())]).into_response();
            }
            "is busy" => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
            "says it is down" | "says it is down and names the request" => {
                let id = match mood {
                    "says it is down" => Value::Null,
                    _ => message["id"].clone(),
                };
                let error = json!({ "code": -32000, "message": "Down until noon." });
                let answer = json!({ "jsonrpc": "2.0", "id": id, "error": error });
                return (StatusCode::SERVICE_UNAVAILABLE, Json(answer)).into_response();
            }
            "ends early" => return (events, Body::empty()).into_response(),
            "cuts off" => {
                let cut = Err::<String, _>(io::Error::other("cut off"));
                return (events, Body::from_stream(stream::iter([cut]))).into_response();
            }
            "leads elsewhere" => {
                return Redirect::temporary("http://nowhere.invalid").into_response();
            }
            "isn't there" => return StatusCode::NOT_FOUND.into_response(),
            "talks nonsense" => return "Welcome!".into_response(),
            "says no" => {
                let error = json!({ "code": -32602, "message": "Not today." });
                let answer = json!({ "jsonrpc": "2.0", "id": message["id"], "error": error });
                return Json(answer).into_response();
            }
            "says no to nobody" => {
                let error = json!({ "code": -32600, "message": "What was that?" });
                let answer = json!({ "jsonrpc": "2.0", "id": null, "error": error });
                return (StatusCode::BAD_REQUEST, Json(answer)).into_response();
            }
            "restarts and answers 404" if kind == Method::GET => {
                return StatusCode::NOT_FOUND.into_response();
            }
            "restarts and answers 400" if kind == Method::GET => {
                return StatusCode::BAD_REQUEST.into_response();
            }
            "restarts and answers 404" | "restarts and answers 400" => {
                return (events, "id: 1\ndata:\n\n").into_response();
            }
            other => panic!("nobody taught it that it {other}"),
        }
        let mut result = match method {
            "server/discover" => json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            "tools/list" => json!({
                "tools": [{
                    "name": "send",
                    "inputSchema": { "type": "object" },
                    "annotations": { "readOnlyHint": true },
                }]
            }),
            _ => json!({ "content": [] }),
        };
        result["resultType"] = json!("complete");
        Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result })).into_response()
    }

    pub async fn proxy(&self) -> (Proxy, Session) {
        let logins = ["work", "home"]
            .map(|label| json!({ "label": label, "url": self.url, "key": key_of(label) }));
        let profile = json!({ "id": PROFILE, "logins": ["work", "home"], "key": APP_KEY });
        let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
        assert_eq!(proxy.tools().await, ["home__send", "work__send"]);
        let me = proxy.signed_in().await;
        (proxy, me)
    }
}

async fn logins(me: &Session) -> Vec<Value> {
    let logins = me.api("GET", "/api/logins", &Value::Null).await;
    logins.message.as_array().unwrap().clone()
}

async fn problems(me: &Session) -> Value {
    let logins = logins(me).await.into_iter();
    let problems = logins.map(|login| {
        let name = login["name"].as_str().unwrap().to_owned();
        (name, login["problem"].clone())
    });
    problems.collect::<serde_json::Map<_, _>>().into()
}

async fn problem_and_reason(me: &Session, name: &str) -> Value {
    let logins = logins(me).await;
    let login = logins.iter().find(|login| login["name"] == name).unwrap();
    json!([login["problem"], login["reason"]])
}

async fn call(proxy: &Proxy, login: &str) -> Reply {
    proxy.call(&Call::new(login, "send", "hello")).await
}

#[tokio::test]
async fn a_problem_is_named_and_lasts_until_a_call_works() {
    let server = MoodyServer::start().await;
    let (proxy, me) = server.proxy().await;
    let dashboard = format!("{}/logins", proxy.dashboard());
    let state = format!("Its state is in the dashboard, at {dashboard}.");
    let wrong_key = format!(
        "The server of the login \"work\" refuses its key. Change the key in the dashboard, at {dashboard}."
    );
    let unknown = |what_happened: &str, state: &str| {
        format!(
            "The login \"work\" {what_happened}, so it isn't known whether the call went through. \
             Check that before you try again.{state}"
        )
    };
    let lost = "lost the connection to its server before the answer came";
    let unanswered = unknown(lost, &format!(" {state}"));
    let got_an_error = unknown(
        "got an error from its server instead of an answer (503)",
        &format!(" {state}"),
    );
    let got_an_unnamed_error = unknown(
        "got an error from its server instead of an answer",
        &format!(" {state} The server said: Down until noon."),
    );
    let got_an_error_about_the_call = unknown(
        "got an error from its server instead of an answer",
        " The server said: What was that?",
    );
    let got_nonsense = unknown("got an answer from its server that can't be used", "");
    let broke_off = unknown(lost, "");
    let unreachable = format!(
        "The server of the login \"work\" can't be reached. The login works again when its server does. {state}"
    );
    let has_an_error = format!(
        "The server of the login \"work\" answers with an error (503). The login works again when its server does. {state}"
    );
    let has_an_unnamed_error = has_an_error.replace(" (503)", "");
    let needs_more = format!(
        "The login \"work\" doesn't have enough access for this, so nothing was done. \
         A key with more access can be entered in the dashboard, at {dashboard}."
    );
    let unusable = format!(
        "The login \"work\" didn't work, because its server gave an answer that can't be used. \
         Check that the server works. {state}"
    );
    let moved = format!(
        "The login \"work\" didn't work, because its address only leads to another one. \
         Add the other address in the dashboard, at {dashboard}."
    );
    let works = json!([null, null]);
    let sign_in = json!(["sign_in", null]);
    let silent = json!(["no_answer", null]);
    let error = json!(["no_answer", "server_error"]);
    let bad_answers = json!(["unusable", "bad_answers"]);
    let elsewhere = json!(["unusable", "leads_elsewhere"]);
    let stays = None;
    let cases = [
        ("works", "works", None, Some(&works)),
        ("says no", "works", Some("Not today."), stays),
        ("refuses", "works", Some(&*wrong_key), Some(&sign_in)),
        (
            "refuses with 401 only",
            "works",
            Some(&wrong_key),
            Some(&sign_in),
        ),
        (
            "refuses with 403 only",
            "works",
            Some(&wrong_key),
            Some(&sign_in),
        ),
        ("wants more access", "works", Some(&needs_more), stays),
        ("refuses in German", "works", Some(&needs_more), stays),
        ("forbids in German", "works", Some(&needs_more), stays),
        ("is busy", "works", Some(&got_an_error), Some(&error)),
        (
            "says it is down",
            "works",
            Some(&got_an_unnamed_error),
            Some(&error),
        ),
        (
            "says it is down and names the request",
            "works",
            Some("Down until noon."),
            stays,
        ),
        (
            "says no to nobody",
            "works",
            Some(&got_an_error_about_the_call),
            stays,
        ),
        ("ends early", "works", Some(&unanswered), Some(&silent)),
        ("cuts off", "works", Some(&unanswered), Some(&silent)),
        ("restarts and answers 404", "works", Some(&broke_off), stays),
        ("restarts and answers 400", "works", Some(&broke_off), stays),
        ("isn't there", "works", Some(&got_nonsense), stays),
        ("talks nonsense", "works", Some(&got_nonsense), stays),
        ("leads elsewhere", "works", Some(&got_nonsense), stays),
        ("works", "refuses", Some(&wrong_key), Some(&sign_in)),
        (
            "works",
            "refuses with 403 only",
            Some(&wrong_key),
            Some(&sign_in),
        ),
        ("works", "wants more access", Some(&needs_more), stays),
        ("works", "is busy", Some(&has_an_error), Some(&error)),
        (
            "works",
            "says it is down",
            Some(&has_an_unnamed_error),
            Some(&error),
        ),
        (
            "works",
            "says it is down and names the request",
            Some(&has_an_unnamed_error),
            Some(&error),
        ),
        ("works", "refuses in German", Some(&needs_more), stays),
        ("works", "cuts off", Some(&unreachable), Some(&silent)),
        (
            "works",
            "talks nonsense",
            Some(&unusable),
            Some(&bad_answers),
        ),
        ("works", "isn't there", Some(&unusable), Some(&bad_answers)),
        ("works", "leads elsewhere", Some(&moved), Some(&elsewhere)),
    ];
    let mut random = random();
    let mut order: Vec<_> = (0..3).flat_map(|_| cases.iter()).collect();
    random.shuffle(&mut order);
    let mut problem = &works;
    for (calls, everything_else, message, leads_to) in order {
        server.set(calls, everything_else);
        let reply = call(&proxy, "work").await;
        let said = reply.message["error"]["message"].as_str();
        assert_eq!(said, *message, "{calls}, {everything_else}: {reply:?}");
        let only_a_list_clears_it = [&bad_answers, &elsewhere].contains(&problem);
        if let Some(new) = *leads_to
            && if new == &works {
                !only_a_list_clears_it
            } else {
                problem != &sign_in
            }
        {
            problem = new;
        }
        let now = problem_and_reason(&me, "work").await;
        assert_eq!(now, *problem, "{calls}, {everything_else}");
        assert_eq!(problem_and_reason(&me, "home").await, works);
        assert!(call(&proxy, "home").await.worked());
    }
    assert!(!proxy.logs().contains("Down until noon"));
    assert_eq!(secrets_in(&proxy.logs()), [""; 0]);
}

#[tokio::test]
async fn a_tool_list_shows_that_a_server_answers_but_not_that_a_key_is_right() {
    let server = MoodyServer::start().await;
    let (proxy, me) = server.proxy().await;
    for (calls, before, after) in [
        ("is busy", "no_answer", json!(null)),
        ("refuses", "sign_in", json!("sign_in")),
    ] {
        server.set(calls, "works");
        call(&proxy, "work").await;
        assert_eq!(problems(&me).await["work"], before);

        proxy.wait(61);
        proxy.sql("update logins set tools_read_at = 'epoch' where label = 'work'");
        logins(&me).await;
        let not_read_yet = "'epoch' in (select tools_read_at from logins)";
        wait_for("The next list", async || {
            (!proxy.holds(not_read_yet)).then_some(())
        })
        .await;
        assert_eq!(problems(&me).await["work"], after);
    }

    server.set("works", "works");
    assert!(call(&proxy, "work").await.worked());
    assert_eq!(problems(&me).await["work"], json!(null));
    server.set("works", "refuses");
    proxy.wait(61);
    wait_for("A refused list", async || {
        (problems(&me).await["work"] == "sign_in").then_some(())
    })
    .await;
    assert_eq!(problems(&me).await["home"], json!(null));
}

#[tokio::test]
async fn a_good_list_ends_only_what_a_refused_list_said() {
    let server = MoodyServer::start().await;
    let (proxy, me) = server.proxy().await;
    let by_a_list = json!(["sign_in", "refused_list"]);
    let by_a_call = json!(["sign_in", null]);
    let works = json!([null, null]);
    let next_list = async || {
        proxy.wait(61);
        proxy.sql("update logins set tools_read_at = 'epoch' where label = 'work'");
        logins(&me).await;
        let read = "not exists (select from logins where tools_read_at = 'epoch')";
        wait_for("A good list", async || proxy.holds(read).then_some(())).await;
    };
    let refused_list = async || {
        let before = server.lists_refused.load(SeqCst);
        for number in 1..=2 {
            proxy.wait(61);
            wait_for("A refused list", async || {
                logins(&me).await;
                (server.lists_refused.load(SeqCst) >= before + number).then_some(())
            })
            .await;
        }
    };

    server.set("works", "refuses");
    refused_list().await;
    assert_eq!(problem_and_reason(&me, "work").await, by_a_list);
    server.set("works", "works");
    next_list().await;
    assert_eq!(problem_and_reason(&me, "work").await, works);

    server.set("refuses", "refuses");
    refused_list().await;
    assert_eq!(problem_and_reason(&me, "work").await, by_a_list);
    call(&proxy, "work").await;
    assert_eq!(problem_and_reason(&me, "work").await, by_a_call);
    refused_list().await;
    assert_eq!(problem_and_reason(&me, "work").await, by_a_call);
    server.set("works", "works");
    next_list().await;
    assert_eq!(problem_and_reason(&me, "work").await, by_a_call);
    assert!(call(&proxy, "work").await.worked());
    assert_eq!(problem_and_reason(&me, "work").await, works);
}

#[tokio::test]
async fn a_failed_list_says_why_until_a_good_one_comes() {
    let server = MoodyServer::start().await;
    let (proxy, me) = server.proxy().await;
    let works = json!([null, null]);
    for (everything_else, with_a_list, without_one) in [
        ("talks nonsense", ["unusable", "bad_answers"], "unusable"),
        ("isn't there", ["unusable", "bad_answers"], "unusable"),
        ("says no", ["unusable", "bad_answers"], "unusable"),
        ("says no to nobody", ["unusable", "bad_answers"], "unusable"),
        (
            "leads elsewhere",
            ["unusable", "leads_elsewhere"],
            "unusable",
        ),
        ("is busy", ["no_answer", "server_error"], "no_answer"),
        (
            "says it is down",
            ["no_answer", "server_error"],
            "no_answer",
        ),
        (
            "says it is down and names the request",
            ["no_answer", "server_error"],
            "no_answer",
        ),
        (
            "refuses in German",
            ["old_list", "list_needs_access"],
            "unusable",
        ),
        (
            "wants more access",
            ["old_list", "list_needs_access"],
            "unusable",
        ),
    ] {
        for (list_from_before, problem) in [(true, with_a_list[0]), (false, without_one)] {
            if !list_from_before {
                proxy.sql("update logins set tools_read_at = null where label = 'work'");
            }
            server.set("works", everything_else);
            proxy.wait(61);
            let expected = json!([problem, with_a_list[1]]);
            wait_for(everything_else, async || {
                (problem_and_reason(&me, "work").await == expected).then_some(())
            })
            .await;
            assert_eq!(problem_and_reason(&me, "home").await, works);

            server.set("works", "works");
            proxy.wait(61);
            wait_for("A good list", async || {
                (problem_and_reason(&me, "work").await == works).then_some(())
            })
            .await;
        }
    }
}

#[tokio::test]
async fn what_an_older_version_saved_goes_before_a_reason_that_doesnt_fit() {
    let server = MoodyServer::start().await;
    let (proxy, me) = server.proxy().await;
    for (reason, problem, shown) in [
        ("bad_answers", "null", json!(["unusable", "bad_answers"])),
        (
            "server_error",
            "'no_answer'",
            json!(["no_answer", "server_error"]),
        ),
        ("server_error", "null", json!([null, null])),
        ("server_error", "'sign_in'", json!(["sign_in", null])),
        ("bad_answers", "'no_answer'", json!(["no_answer", null])),
        ("list_too_long", "'client_id'", json!(["client_id", null])),
        (
            "from_a_newer_version",
            "'no_answer'",
            json!(["no_answer", null]),
        ),
    ] {
        proxy.sql(&format!(
            "update logins set reason = '{reason}', problem = {problem} where label = 'work'"
        ));
        let now = problem_and_reason(&me, "work").await;
        assert_eq!(now, shown, "{reason}, {problem}");
    }
}

#[tokio::test]
async fn a_new_key_or_address_clears_the_problem_and_a_new_note_doesnt() {
    let server = MoodyServer::start().await;
    let (proxy, me) = server.proxy().await;
    server.set("refuses", "works");
    let path = path(&me, "work").await;
    for (change, problem) in [
        (json!({ "note": "Old" }), json!("sign_in")),
        (json!({ "url": format!("{}?a=b", server.url) }), json!(null)),
        (json!({ "key": key_of("another") }), json!(null)),
    ] {
        call(&proxy, "work").await;
        let changed = me.api("PATCH", &path, &change).await;
        assert_eq!(changed.message["problem"], problem, "{changed:?}");
    }
    assert!(call(&proxy, "work").await.worked());
}

async fn path(me: &Session, name: &str) -> String {
    let logins = logins(me).await;
    let login = logins.iter().find(|it| it["name"] == name).unwrap();
    format!("/api/logins/{}", login["id"])
}

#[tokio::test]
async fn a_late_refusal_of_the_old_key_says_nothing_about_the_new_one() {
    let server = MoodyServer::start().await;
    let (proxy, me) = server.proxy().await;
    let path = path(&me, "work").await;
    server.set("refuses late", "works");
    let new_key = json!({ "key": key_of("another") });
    let change = async {
        server.held.acquire().await.unwrap().forget();
        let changed = me.api("PATCH", &path, &new_key).await;
        server.let_go.add_permits(1);
        changed
    };
    let (late, changed) = tokio::join!(call(&proxy, "work"), change);
    assert_eq!(changed.status, 200, "{changed:?}");
    assert!(!late.worked());
    assert_eq!(problems(&me).await["work"], json!(null));
}

#[tokio::test]
async fn of_two_new_keys_the_one_saved_first_stays() {
    let server = MoodyServer::start().await;
    let (proxy, me) = server.proxy().await;
    let path = path(&me, "home").await;
    server.set("refuses", "works late");
    let (slow_key, quick_key) = (key_of("work"), key_of("another"));
    let (slow_key, quick_key) = (json!({ "key": slow_key }), json!({ "key": quick_key }));
    let quick = async {
        server.held.acquire().await.unwrap().forget();
        let quick = me.api("PATCH", &path, &quick_key).await;
        server.let_go.add_permits(100);
        quick
    };
    let (slow, quick) = tokio::join!(me.api("PATCH", &path, &slow_key), quick);
    assert_eq!(quick.status, 200, "{quick:?}");
    assert_eq!(
        slow.message["error"],
        "This login was changed or deleted meanwhile. Reload the page."
    );
    assert!(call(&proxy, "home").await.worked());
}

#[tokio::test]
async fn a_login_without_a_key_of_its_own_is_told_what_it_can_change() {
    let server = TestServer::locked().await;
    let in_address = format!("{}?key={}", server.url(), key_of("wrong"));
    let setup = json!({
        "logins": [
            { "label": "address", "url": in_address, "key": "" },
            { "label": "open", "url": server.url(), "key": "" },
        ],
        "profiles": [{ "id": PROFILE, "logins": ["address", "open"], "key": APP_KEY }],
    });
    let proxy = Proxy::start_with(&setup).await;
    let dashboard = format!("in the dashboard, at {}/logins.", proxy.dashboard());
    for (login, why) in [
        (
            "address",
            "refuses its address. Sign in, or change the address if its key is in there,",
        ),
        (
            "open",
            "needs a sign-in now. Sign in or give the login a key",
        ),
    ] {
        let reply = call(&proxy, login).await;
        let expected = format!("The server of the login {login:?} {why} {dashboard}");
        let message = reply.message["error"]["message"].as_str().unwrap();
        assert!(message.ends_with(&expected), "{message}");
    }
    let me = proxy.signed_in().await;
    let expected = json!({ "address": "sign_in", "open": "sign_in" });
    assert_eq!(problems(&me).await, expected);
    assert_eq!(secrets_in(&proxy.logs()), [""; 0]);
}
