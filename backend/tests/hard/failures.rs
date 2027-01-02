use crate::common;

use common::{
    old_app::{OldApp, Running, answer, with_progress},
    *,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    pin::pin,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{select, sync::watch, task::JoinSet, time::sleep};

const CALLS_AT_ONCE_PER_SESSION: usize = 2;
const ERROR_OF_A_RESTARTED_SERVER: &str = "Bad Request: Server not initialized";
const LONGEST_WAY_TO_A_SERVER: Duration = Duration::from_secs(1);
const LONGEST_WAY_TO_THE_DATABASE: Duration = Duration::from_secs(1);

const LOGINS: [(&str, usize, &str); 5] = [
    ("office", 0, "work"),
    ("garden", 0, "home"),
    ("attic", 1, "work"),
    ("harbor", 2, "work"),
    ("studio", 3, "home"),
];
const OLD_SERVERS: [usize; 2] = [0, 1];

fn server_of(label: &str) -> usize {
    LOGINS.iter().find(|login| login.0 == label).unwrap().1
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Quick,
    Asks(&'static str),
    ReportsProgress,
    IsCancelled,
    GoesSilent,
}

#[derive(Debug)]
enum End {
    Answer(Value),
    Cancelled,
    ConnectionLost,
}

#[derive(Debug)]
struct Made {
    session: usize,
    call: Call,
    kind: Kind,
    sent: Instant,
    ended: Instant,
    was_asked: bool,
    answers: Vec<Value>,
    heard: usize,
    end: End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Trouble {
    Silence,
    ServerDown(usize),
    ProxyKilled,
}

#[derive(Debug)]
struct Period {
    trouble: Trouble,
    begins: Instant,
    ends: Instant,
}

impl Made {
    fn was_troubled(&self, troubles: &[Period]) -> bool {
        self.was_troubled_until(self.ended, troubles)
    }

    fn was_troubled_until(&self, end: Instant, troubles: &[Period]) -> bool {
        troubles.iter().any(|period| {
            let its_own = match period.trouble {
                Trouble::ServerDown(server) => server == server_of(&self.call.login),
                _ => true,
            };
            its_own && self.sent <= period.ends && period.begins <= end
        })
    }

    fn may_be_missing_in_activity(&self, troubles: &[Period]) -> bool {
        troubles.iter().any(|period| {
            period.trouble == Trouble::ProxyKilled
                && self.sent <= period.ends
                && period.begins <= self.ended + LONGEST_WAY_TO_THE_DATABASE
        })
    }

    fn worked(&self) -> bool {
        matches!(&self.end, End::Answer(answer) if outcome(answer) == "worked")
    }
}

fn outcome(answer: &Value) -> &'static str {
    let result = &answer["result"];
    if result["resultType"] == "input_required" {
        return "asked";
    }
    if result["content"].is_array() {
        return if result["isError"] == true {
            "tool_error"
        } else {
            "worked"
        };
    }
    let why = answer["error"]["message"].as_str();
    let why = why.unwrap_or_else(|| panic!("neither a result nor an error: {answer}"));
    if why.contains("isn't known") || why == ERROR_OF_A_RESTARTED_SERVER {
        "not_known"
    } else {
        "not_done"
    }
}

enum App {
    Old(OldApp),
    New { url: String, key: String },
}

struct Expected {
    login: String,
    answer: &'static str,
    was_asked: bool,
}

struct Session {
    number: usize,
    app: App,
    questions: Mutex<BTreeMap<String, Expected>>,
    servers: Arc<[TestServer; 4]>,
}

impl Session {
    async fn begin(&self, call: &Call, more: &Value) -> Option<Running> {
        match &self.app {
            App::Old(app) => app.try_begin_with_progress(call).await,
            App::New { url, key } => {
                let mut parameters = with_progress(call);
                for (name, value) in more.as_object().into_iter().flatten() {
                    parameters[name] = value.clone();
                }
                let key = format!("Bearer {key}");
                let headers = [("authorization", &*key)];
                let sent = Proxy::try_send_to(url, &headers, "tools/call", parameters).await;
                Some(Running::reading(1, sent.ok()?))
            }
        }
    }

    fn decide(&self, question: &Value) -> (String, &'static str) {
        let message = question["params"]["message"].as_str().unwrap();
        let (label, rest) = message.strip_prefix('[').unwrap().split_once("] ").unwrap();
        let text = rest.split_once(' ').unwrap().1.strip_suffix('?').unwrap();
        let mut questions = self.questions.lock().unwrap();
        let Some(expected) = questions.get_mut(text) else {
            panic!("a session without that call was asked {question}");
        };
        assert_eq!(expected.login, label, "{question}");
        expected.was_asked = true;
        (text.to_owned(), expected.answer)
    }

    async fn make(&self, call: Call, kind: Kind, steps: u32, pause: Duration) -> Made {
        if let Kind::Asks(answer) = kind {
            let expected = Expected {
                login: call.login.clone(),
                answer,
                was_asked: false,
            };
            let mut questions = self.questions.lock().unwrap();
            questions.insert(call.text.clone(), expected);
        }
        let mut made = Made {
            session: self.number,
            call: call.clone(),
            kind,
            sent: Instant::now(),
            ended: Instant::now(),
            was_asked: false,
            answers: Vec::new(),
            heard: 0,
            end: End::ConnectionLost,
        };
        made.end = self.follow(&mut made, steps, pause).await;
        made.ended = Instant::now();
        let question = self.questions.lock().unwrap().remove(&call.text);
        made.was_asked = question.is_some_and(|question| question.was_asked);
        made
    }

    async fn follow(&self, made: &mut Made, steps: u32, pause: Duration) -> End {
        let call = made.call.clone();
        let server = &self.servers[server_of(&call.login)];
        let first_step = u32::from_str_radix(&call.text[..7], 16).unwrap();
        let mut work = pin!(async {
            if matches!(made.kind, Kind::Quick | Kind::Asks(_)) {
                return std::future::pending().await;
            }
            while !server.is_working_on(&call.text).await {
                sleep(Duration::from_millis(20)).await;
            }
            for step in 0..steps {
                let report = json!({ "text": call.text, "step": first_step + step });
                server.try_to("report", &report).await;
                sleep(pause).await;
            }
            match made.kind {
                Kind::IsCancelled => (),
                Kind::GoesSilent => std::future::pending().await,
                _ => {
                    let end = json!({ "text": call.text, "worked": true });
                    server.try_to("end-work", &end).await;
                    std::future::pending().await
                }
            }
        });
        let Some(mut running) = self.begin(&call, &Value::Null).await else {
            return End::ConnectionLost;
        };
        let mut furthest = f64::NEG_INFINITY;
        loop {
            let message = select! {
                message = running.next() => message,
                () = &mut work => {
                    if let App::Old(app) = &self.app {
                        app.try_cancel(&running).await;
                    }
                    return End::Cancelled;
                }
            };
            let Some(message) = message else {
                return End::ConnectionLost;
            };
            if message["method"] == "notifications/progress" {
                let progress = &message["params"];
                assert_eq!(progress["progressToken"], *call.text, "{call:?}: {message}");
                let step = progress["progress"].as_f64().unwrap();
                let own = f64::from(first_step)..f64::from(first_step + steps);
                assert!(
                    own.contains(&step) && step > furthest,
                    "{call:?}: {message}"
                );
                furthest = step;
                made.heard += 1;
                continue;
            }
            if message["method"] == "elicitation/create" {
                let (text, action) = self.decide(&message);
                let of_a_new_server = !OLD_SERVERS.contains(&server_of(&call.login));
                assert!(!of_a_new_server || text == call.text, "{call:?}: {message}");
                let App::Old(app) = &self.app else {
                    panic!("a new app was asked like an old one: {message}");
                };
                app.try_answer(&message, action).await;
                continue;
            }
            assert_eq!(message["id"], running.id, "{call:?}: {message}");
            if outcome(&message) != "asked" {
                return End::Answer(message);
            }
            let asked = &message["result"];
            let (text, action) = self.decide(&asked["inputRequests"]["sure"]);
            assert_eq!(text, call.text, "{message}");
            let given = json!({
                "inputResponses": { "sure": answer(action) },
                "requestState": asked["requestState"],
            });
            made.answers.push(message);
            let Some(next) = self.begin(&call, &given).await else {
                return End::ConnectionLost;
            };
            running = next;
        }
    }
}

fn any_kind(random: &mut fastrand::Rng, can_be_asked: bool) -> Kind {
    match random.u32(0..10) {
        0..=2 => Kind::Quick,
        3..=5 if can_be_asked => Kind::Asks(
            random
                .choice(["accept", "accept", "decline", "cancel"])
                .unwrap(),
        ),
        3..=7 => Kind::ReportsProgress,
        8 => Kind::IsCancelled,
        _ => Kind::GoesSilent,
    }
}

fn tool_for(kind: Kind, asks_while_it_runs: bool) -> &'static str {
    match kind {
        Kind::Quick => "search",
        Kind::Asks(_) if asks_while_it_runs => "remove",
        Kind::Asks(_) => "delete",
        _ => "work",
    }
}

#[tokio::test]
async fn nothing_gets_mixed_up_when_servers_and_the_proxy_fail() {
    let servers = Arc::new([
        TestServer::busy(&["work", "home"], Some("refuses")).await,
        TestServer::busy(&["work"], Some("refuses")).await,
        TestServer::busy(&["work"], None).await,
        TestServer::busy(&["home"], None).await,
    ]);
    let logins = LOGINS.map(|(label, server, account)| {
        json!({ "label": label, "url": servers[server].url(), "key": key_of(account) })
    });
    let labels = LOGINS.map(|login| login.0);
    let profile = json!({ "id": PROFILE, "logins": labels, "key": APP_KEY });
    let mut proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    let url = proxy.url();
    let mut sessions = Vec::new();
    for key in [APP_KEY.to_owned(), proxy.key_for(&url)] {
        for _ in 0..2 {
            sessions.push(App::Old(OldApp::with_forms_at(&url, &key).await));
        }
    }
    let key = proxy.key_for(&url);
    sessions.push(App::New { url, key });
    let tools = proxy.tools().await;
    assert!(
        labels
            .iter()
            .all(|it| tools.contains(&format!("{it}__work")))
    );

    let mut random = random();
    let (stop, stopped) = watch::channel(false);
    let mut apps = JoinSet::new();
    for (number, app) in sessions.into_iter().enumerate() {
        let session = Arc::new(Session {
            number,
            app,
            questions: Mutex::default(),
            servers: servers.clone(),
        });
        for _ in 0..CALLS_AT_ONCE_PER_SESSION {
            let (session, stopped, mut random) = (session.clone(), stopped.clone(), random.fork());
            apps.spawn(async move {
                let mut made = Vec::new();
                while !*stopped.borrow() {
                    let label = random.choice(labels).unwrap();
                    let is_old = OLD_SERVERS.contains(&server_of(label));
                    let can_be_asked = !is_old || matches!(session.app, App::Old(_));
                    let kind = any_kind(&mut random, can_be_asked);
                    let text = format!("{:016x}", random.u64(..));
                    let call = Call::new(label, tool_for(kind, is_old), &text);
                    let steps = random.u32(0..4);
                    let pause = Duration::from_millis(random.u64(0..60));
                    made.push(session.make(call, kind, steps, pause).await);
                    sleep(Duration::from_millis(random.u64(0..20))).await;
                }
                made
            });
        }
    }

    let mut plan = vec![Trouble::Silence; 3];
    plan.extend([Trouble::ProxyKilled; 2]);
    plan.extend((0..servers.len()).map(Trouble::ServerDown));
    random.shuffle(&mut plan);
    let mut troubles = Vec::new();
    for trouble in plan {
        sleep(Duration::from_millis(random.u64(300..900))).await;
        let begins = Instant::now();
        match trouble {
            Trouble::Silence => proxy.be_silent_for(241),
            Trouble::ServerDown(server) => {
                servers[server].go_down();
                sleep(Duration::from_millis(random.u64(0..300))).await;
                servers[server].come_back();
            }
            Trouble::ProxyKilled => proxy.kill_and_start_again().await,
        }
        troubles.push(Period {
            trouble,
            begins,
            ends: Instant::now(),
        });
    }
    stop.send(true).unwrap();
    let mut made = Vec::new();
    while !apps.is_empty() {
        let begins = Instant::now();
        proxy.be_silent_for(241);
        troubles.push(Period {
            trouble: Trouble::Silence,
            begins,
            ends: Instant::now(),
        });
        let next_silence = sleep(Duration::from_secs(1));
        let mut next_silence = pin!(next_silence);
        loop {
            select! {
                Some(by_one) = apps.join_next() => made.extend(by_one.unwrap()),
                () = &mut next_silence => break,
                else => break,
            }
        }
    }

    let mut ends = BTreeMap::<_, usize>::new();
    for it in &made {
        let end = match &it.end {
            End::Answer(answer) => outcome(answer),
            End::Cancelled => "cancelled",
            End::ConnectionLost => "connection lost",
        };
        *ends.entry(format!("{:?}: {end}", it.kind)).or_default() += 1;
    }
    println!("{ends:#?}");

    the_servers_agree(&made, &servers, &troubles).await;
    activity_agrees(&made, &proxy, &troubles).await;
    for kind in [Kind::Quick, Kind::Asks("accept"), Kind::ReportsProgress] {
        let worked = made.iter().filter(|it| it.kind == kind && it.worked());
        assert!(worked.count() > 5, "{kind:?}");
    }
    assert!(made.iter().map(|it| it.heard).sum::<usize>() > 10);
}

fn another_call_may_have_asked_for(it: &Made, made: &[Made]) -> bool {
    OLD_SERVERS.contains(&server_of(&it.call.login))
        && made.iter().any(|other| {
            other.kind == Kind::IsCancelled
                && (other.session, &other.call.login) == (it.session, &it.call.login)
                && it.sent <= other.ended
                && other.sent <= it.ended
        })
}

async fn the_servers_agree(made: &[Made], servers: &[TestServer; 4], troubles: &[Period]) {
    let mut arrived: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    let (mut did, mut deleted, mut told_to_stop) = (Vec::new(), Vec::new(), BTreeSet::new());
    for (number, server) in servers.iter().enumerate() {
        for request in server.calls().await {
            let arrived = arrived.entry(request.text.unwrap()).or_default();
            arrived.push((number, request.account.unwrap()));
        }
        did.extend(server.did().await);
        deleted.extend(server.deleted().await);
        told_to_stop.extend(server.told_to_stop().await);
    }
    for Made { call, kind, .. } in made {
        let at = arrived.remove(&call.text).unwrap_or_default();
        let (_, server, account) = LOGINS.iter().find(|login| login.0 == call.login).unwrap();
        let own = (*server, (*account).to_owned());
        assert!(at.iter().all(|it| *it == own), "{call:?} arrived at {at:?}");
        let is_called_again = matches!(kind, Kind::Asks(_)) && !OLD_SERVERS.contains(server);
        let most = if is_called_again { 2 } else { 1 };
        assert!(at.len() <= most, "{call:?} arrived at {at:?}");
    }
    assert!(arrived.is_empty(), "nobody asked for {arrived:?}");

    for it in made {
        let times = |list: &[String]| list.iter().filter(|text| **text == it.call.text).count();
        let done = times(&did) + times(&deleted);
        assert!(done <= 1, "done {done} times: {it:?}");
        if let Kind::Asks(action) = it.kind {
            let yes = action == "accept" && it.was_asked;
            assert!(yes || done == 0, "deleted without a yes: {it:?}");
        }
        let troubled = it.was_troubled(troubles);
        match &it.end {
            End::Answer(answer) => match outcome(answer) {
                "worked" => {
                    assert_eq!(done, 1, "{it:?}");
                    let account = LOGINS.iter().find(|login| login.0 == it.call.login);
                    let text = answer["result"]["content"][0]["text"].as_str().unwrap();
                    let (by, what) = text.split_once(' ').unwrap();
                    assert_eq!(by, account.unwrap().2, "{it:?}");
                    assert!(what.ends_with(&it.call.text), "{it:?}");
                }
                "not_done" => assert!(troubled && done == 0, "{it:?}"),
                "not_known" => assert!(troubled, "{it:?}"),
                _ => {
                    let no = matches!(it.kind, Kind::Asks("decline" | "cancel"));
                    let yes_was_lost = it.kind == Kind::Asks("accept")
                        && (troubled || another_call_may_have_asked_for(it, made));
                    assert!(done == 0 && (no || yes_was_lost), "{it:?}");
                }
            },
            End::Cancelled => {
                let told_by = it.ended + LONGEST_WAY_TO_A_SERVER;
                assert!(
                    it.was_troubled_until(told_by, troubles)
                        || told_to_stop.contains(&it.call.text),
                    "never stopped: {it:?}"
                );
            }
            End::ConnectionLost => assert!(troubled, "{it:?}"),
        }
    }
}

async fn activity(proxy: &Proxy) -> Vec<Value> {
    wait_for("The end of every call in the database", async || {
        let calls = proxy.saved_calls().await;
        let all_ended = calls.iter().all(|call| call["outcome"].is_string());
        all_ended.then_some(())
    })
    .await;
    let me = proxy.signed_in().await;
    let mut shown = Vec::new();
    let mut page = "/api/calls".to_owned();
    loop {
        let reply = me.api("GET", &page, &Value::Null).await.message;
        shown.extend_from_slice(reply["calls"].as_array().unwrap());
        if reply["has_older"] == false {
            return shown;
        }
        page = format!("/api/calls?before={}", shown.last().unwrap()["id"]);
    }
}

async fn activity_agrees(made: &[Made], proxy: &Proxy, troubles: &[Period]) {
    let mut sure = BTreeMap::<_, usize>::new();
    let mut unsure = BTreeMap::<_, usize>::new();
    for it in made {
        let tool = (it.call.login.clone(), it.call.tool.clone());
        let last = match &it.end {
            End::Answer(answer) => Some(outcome(answer)),
            End::Cancelled if !it.was_troubled(troubles) => Some("stopped"),
            _ => None,
        };
        let outcomes = it.answers.iter().map(|_| Some("asked")).chain([last]);
        for outcome in outcomes {
            match outcome {
                Some(outcome) if !it.may_be_missing_in_activity(troubles) => {
                    *sure.entry((tool.clone(), outcome.to_owned())).or_default() += 1;
                }
                _ => *unsure.entry(tool.clone()).or_default() += 1,
            }
        }
    }
    let saved = activity(proxy).await;
    let mut rows = BTreeMap::<_, usize>::new();
    for call in saved {
        let [login, tool, outcome] =
            ["login", "tool", "outcome"].map(|it| call[it].as_str().unwrap().to_owned());
        *rows.entry(((login, tool), outcome)).or_default() += 1;
    }
    for (what, count) in &sure {
        let saved = rows.get(what).copied().unwrap_or_default();
        assert!(saved >= *count, "{what:?}: {count} seen, {saved} saved");
    }
    for (what, saved) in &rows {
        let seen = sure.get(what).copied().unwrap_or_default();
        let most = seen + unsure.get(&what.0).copied().unwrap_or_default();
        assert!(*saved <= most, "{what:?}: {saved} saved, {most} at most");
    }
}
