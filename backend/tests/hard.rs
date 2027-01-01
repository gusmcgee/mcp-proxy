use crate::{access_on_calls::Setup, common};

use axum::{Json, Router, extract::State, routing::post};
use backend::store::{Credential, NewLogin};
use common::*;
use futures_util::future::join_all;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::watch, task::JoinSet};

const LABELS: [&str; 2] = ["office", "garden"];

const APPS: usize = 8;

type Account = (&'static str, String);

struct Life {
    label: &'static str,
    account: Account,
    begins: Instant,
    is_there: Instant,
    ends: Option<Instant>,
    is_gone: Option<Instant>,
}

impl Life {
    fn may_serve(&self, call: &Made) -> bool {
        self.label == call.label
            && self.begins <= call.answered
            && self.is_gone.is_none_or(|gone| call.sent <= gone)
    }

    fn has_to_serve(&self, call: &Made) -> bool {
        self.label == call.label
            && self.is_there <= call.sent
            && self.ends.is_none_or(|ends| call.answered <= ends)
    }
}

#[derive(Debug)]
struct Made {
    label: &'static str,
    text: String,
    sent: Instant,
    answered: Instant,
    reply: Reply,
}

#[tokio::test]
async fn a_name_used_again_never_leads_to_the_deleted_login() {
    let it = Setup::start(Habits::default()).await;
    let keys = TestServer::start(&["work", "home"]).await;
    let mut random = random();

    let answers: Arc<[AtomicUsize; APPS]> = Arc::default();
    let (stop, stopped) = watch::channel(false);
    let mut apps = JoinSet::new();
    for app in 0..APPS {
        let (url, stopped, mut random) = (it.proxy.url(), stopped.clone(), random.fork());
        let answers = answers.clone();
        apps.spawn(async move {
            let mut made = Vec::new();
            while !*stopped.borrow() {
                let label = random.choice(LABELS).unwrap();
                let text = format!("{:x}", random.u64(..));
                let call = Call::new(label, "search", &text);
                let sent = Instant::now();
                let reply = Proxy::call_at(&url, APP_KEY, &call).await;
                made.push(Made {
                    label,
                    text,
                    sent,
                    answered: Instant::now(),
                    reply,
                });
                answers[app].fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_millis(random.u64(0..20))).await;
            }
            made
        });
    }

    let mut lives: Vec<Life> = Vec::new();
    let mut now = BTreeMap::new();
    let answers_now = || answers.each_ref().map(|one| one.load(Ordering::Relaxed));
    let mut answers_when_access_ended = [0; APPS];
    for round in 0..16 {
        let label = LABELS[round % 2];
        if let Some((id, life)) = now.remove(label) {
            let life: &mut Life = &mut lives[life];
            life.ends = Some(Instant::now());
            let path = format!("/api/logins/{id}");
            let deleted = it.me.api("DELETE", &path, &Value::Null).await;
            assert_eq!(deleted.status, 204, "{deleted:?}");
            life.is_gone = Some(Instant::now());
        }
        let server = random.choice(["keys", "sign-in"]).unwrap();
        let account = random.choice(["work", "home"]).unwrap();
        let new = match server {
            "keys" => NewLogin {
                label: label.into(),
                url: keys.url().parse().unwrap(),
                note: String::new(),
                credential: Credential::Key {
                    header: None,
                    key: key_of(account).into(),
                },
                profiles: vec![PROFILE.into()],
            },
            _ => it.server.login(label, account).await,
        };
        let begins = Instant::now();
        let id = it.store.add_login(&new).await.unwrap().unwrap();
        now.insert(label, (id, lives.len()));
        lives.push(Life {
            label,
            account: (server, account.to_owned()),
            begins,
            is_there: Instant::now(),
            ends: None,
            is_gone: None,
        });
        tokio::time::sleep(Duration::from_millis(random.u64(50..250))).await;
        if random.bool() {
            wait_for("An answer to every call that lost its access", async || {
                let mut both = answers_now().into_iter().zip(answers_when_access_ended);
                both.all(|(now, then)| now > then).then_some(())
            })
            .await;
            it.server.wait(3601).await;
            answers_when_access_ended = answers_now();
        }
        if random.bool() {
            it.proxy.wait(3601);
        }
        tokio::time::sleep(Duration::from_millis(random.u64(0..100))).await;
    }
    stop.send(true).unwrap();
    let made: Vec<Made> = apps.join_all().await.into_iter().flatten().collect();

    let mut arrived: BTreeMap<String, Vec<Account>> = BTreeMap::new();
    for (server, calls) in [
        ("keys", keys.calls().await),
        ("sign-in", it.server.calls().await),
    ] {
        for call in calls {
            if let Some(account) = call.account {
                let arrived = arrived.entry(call.text.unwrap()).or_default();
                arrived.push((server, account));
            }
        }
    }
    let mut served_by = BTreeMap::new();
    for call in &made {
        let arrived = arrived.remove(&call.text).unwrap_or_default();
        let may_serve = lives.iter().filter(|life| life.may_serve(call));
        let allowed: Vec<_> = may_serve.map(|life| &life.account).collect();
        assert!(arrived.len() <= 1, "{call:?} arrived twice: {arrived:?}");
        assert!(
            arrived.iter().all(|account| allowed.contains(&account)),
            "{call:?} arrived at {arrived:?}, not at {allowed:?}"
        );
        for (_, account) in arrived {
            served_by.insert(&call.text, account);
        }
    }
    assert!(arrived.is_empty(), "nobody asked for {arrived:?}");

    let mut worked = 0;
    for call in &made {
        if call.reply.worked() {
            let account = served_by.get(&call.text);
            let account = account.unwrap_or_else(|| panic!("{call:?} never arrived"));
            let text = &call.reply.message["result"]["content"][0]["text"];
            assert_eq!(text, &format!("{account} found {}", call.text));
            worked += 1;
        } else {
            let has_to_work = lives.iter().any(|life| life.has_to_serve(call));
            assert!(!has_to_work, "{call:?}\n{}", it.proxy.logs());
        }
    }
    println!("{worked} of {} calls worked", made.len());
    assert!(worked > 50 && worked < made.len() && it.server.renewals().await > 0);
}

const DAY: i64 = 24 * 3600;

#[tokio::test]
async fn a_restart_with_a_wrong_clock_keeps_every_login() {
    let mut it = Setup::start_on(postgres_of_its_own().await, Habits::default()).await;
    for login in ["work", "home"] {
        it.add(login, login).await;
    }
    let signed_in = it.server.visits().await.len();

    let mut calls = Vec::new();
    for (clock, moved_by) in [
        ("a day behind", -DAY),
        ("a day ahead", 2 * DAY),
        ("right again", -DAY),
    ] {
        it.server.wait(3601).await;
        it.proxy.wait(moved_by);
        it.proxy.restart().await;
        for number in 0..4 {
            let login = ["work", "home"][number % 2];
            let call = Call::new(login, "search", &format!("{clock} {number}"));
            let reply = it.proxy.call(&call).await;
            assert!(reply.worked(), "{call:?}: {reply:?}\n{}", it.proxy.logs());
            calls.push(call);
        }
    }
    let mut arrived = it.server.calls().await;
    arrived.retain(|call| call.account.is_some());
    assert_eq!(mistakes(&calls, &arrived), [""; 0]);
    let since = it.server.visits().await.split_off(signed_in);
    assert!(
        since
            .iter()
            .all(|visit| visit.grant.as_deref() == Some("refresh_token")),
        "{since:?}"
    );
    assert_eq!(since.len(), 2 * 3, "one renewal per login and restart");
}

const MANY: usize = 240;
const PER_PAGE: usize = 50;

struct LargeServer {
    url: String,
    tools: Arc<Vec<Value>>,
    called: Called,
}

type Called = Arc<Mutex<Vec<(String, String)>>>;

impl LargeServer {
    async fn start(tools: Vec<Value>) -> Self {
        let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (tools, called) = (Arc::new(tools), Called::default());
        let state = (tools.clone(), called.clone());
        let server = Router::new()
            .route("/mcp", post(Self::answer))
            .with_state(state);
        tokio::spawn(async { axum::serve(listener, server).await });
        Self {
            url: format!("http://{}:{port}/mcp", outside()),
            tools,
            called,
        }
    }

    async fn answer(
        State((tools, called)): State<(Arc<Vec<Value>>, Called)>,
        Json(message): Json<Value>,
    ) -> Json<Value> {
        let asked = &message["params"];
        let mut result = match message["method"].as_str().unwrap() {
            "server/discover" => json!({
                "supportedVersions": ["2026-07-28"],
                "capabilities": { "tools": {} },
                "ttlMs": 0,
                "cacheScope": "private",
            }),
            "tools/list" => {
                let page = asked["cursor"]
                    .as_str()
                    .map_or(0, |page| page.parse().unwrap());
                let mut pages = tools.chunks(PER_PAGE);
                let mut result = json!({ "tools": pages.nth(page).unwrap() });
                if pages.next().is_some() {
                    result["nextCursor"] = json!((page + 1).to_string());
                }
                result
            }
            _ => {
                let [name, text] = [&asked["name"], &asked["arguments"]["text"]]
                    .map(|said| said.as_str().unwrap().to_owned());
                let content = json!([{ "type": "text", "text": format!("{name} {text}") }]);
                called.lock().unwrap().push((name, text));
                json!({ "content": content })
            }
        };
        result["resultType"] = json!("complete");
        Json(json!({ "jsonrpc": "2.0", "id": message["id"], "result": result }))
    }
}

fn made_up_tool(random: &mut fastrand::Rng, number: usize) -> Value {
    const WORDS: [&str; 12] = [
        "garden",
        "märchen",
        "lantern",
        "harbor",
        "列車",
        "pebble",
        "orchard",
        "\"quoted\"",
        "violin",
        "<b>bold</b>",
        "compass",
        "line\nbreak",
    ];
    let mut words = |most: usize| {
        let words: Vec<_> = (0..random.usize(1..=most))
            .map(|_| *random.choice(&WORDS).unwrap())
            .collect();
        words.join(" ")
    };
    let mut properties = json!({ "text": { "type": "string", "description": words(40) } });
    for parameter in 0..number % 12 {
        properties[format!("option_{parameter}")] = json!({
            "description": words(30),
            "anyOf": [
                { "type": "array", "items": { "$ref": "#/$defs/choice" } },
                { "type": "object", "properties": { "after": { "type": "string", "format": "date-time" } } },
                { "type": "null" },
            ],
        });
    }
    let mut tool = json!({
        "name": format!("{}.{number}-made_up", "long".repeat(number % 25)),
        "description": words(400),
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": ["text"],
            "$defs": { "choice": { "enum": [words(3), words(3)] } },
        },
    });
    if random.bool() {
        tool["annotations"] = json!({ "readOnlyHint": random.bool() });
    }
    tool
}

fn named(tools: &[Value]) -> BTreeMap<&str, &Value> {
    let named = tools
        .iter()
        .map(|tool| (tool["name"].as_str().unwrap(), tool));
    named.collect()
}

#[tokio::test]
async fn every_tool_of_a_large_server_can_be_seen_and_called() {
    let mut random = random();
    let tools = (0..MANY).map(|number| made_up_tool(&mut random, number));
    let server = LargeServer::start(tools.collect()).await;
    let login = json!({ "label": "large", "url": server.url, "key": key_of("work") });
    let profile = json!({ "id": PROFILE, "logins": ["large"], "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await;

    let mut expected = server.tools.to_vec();
    for tool in &mut expected {
        tool["name"] = json!(format!("large__{}", tool["name"].as_str().unwrap()));
    }
    let list = Proxy::list_tools(&proxy.url(), APP_KEY).await;
    let only_reading = expected
        .iter()
        .filter(|tool| tool["annotations"]["readOnlyHint"] == true);
    let only_reading: Vec<_> = only_reading.cloned().collect();
    let seen = list.message["result"]["tools"].as_array().unwrap();
    assert_eq!(named(seen), named(&only_reading));

    let me = proxy.signed_in().await;
    let logins = me.api("GET", "/api/logins", &Value::Null).await;
    let path = format!(
        "/api/profiles/{PROFILE}/logins/{}/tools",
        logins.message[0]["id"]
    );
    let names: Vec<_> = server
        .tools
        .iter()
        .map(|tool| tool["name"].clone())
        .collect();
    let switched = me
        .api("PUT", &path, &json!({ "on": names, "off": [] }))
        .await;
    assert_eq!(switched.status, 204, "{switched:?}");
    let list = Proxy::list_tools(&proxy.url(), APP_KEY).await;
    let seen = list.message["result"]["tools"].as_array().unwrap();
    assert_eq!((seen.len(), named(seen)), (MANY, named(&expected)));

    let mut calls = Vec::new();
    for name in &names {
        let text = format!("{:x}", random.u64(..));
        calls.push(Call::new("large", name.as_str().unwrap(), &text));
    }
    for some in calls.chunks(20) {
        let replies = join_all(some.iter().map(|call| proxy.call(call))).await;
        for (reply, call) in replies.iter().zip(some) {
            assert!(reply.worked(), "{call:?}: {reply:?}");
            let text = &reply.message["result"]["content"][0]["text"];
            assert_eq!(text, &format!("{} {}", call.tool, call.text));
        }
    }
    let mut called = server.called.lock().unwrap().clone();
    let mut meant: Vec<_> = calls
        .into_iter()
        .map(|call| (call.tool, call.text))
        .collect();
    called.sort();
    meant.sort();
    assert_eq!(called, meant);
}
