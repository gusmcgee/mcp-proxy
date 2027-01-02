use super::*;
use serde::de::DeserializeOwned;
use std::{
    io::{BufRead, BufReader, Write},
    process::{ChildStdin, ChildStdout},
    sync::Mutex,
};

pub fn outside() -> IpAddr {
    // Connecting a UDP socket sends nothing. It only picks the address to send from.
    let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
    socket
        .connect("192.0.2.1:9")
        .expect("this machine has no network");
    socket.local_addr().unwrap().ip()
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Request {
    pub account: Option<String>,
    pub method: Option<String>,
    pub tool: Option<String>,
    pub text: Option<String>,
}

const NO_KEY: &str = "";

struct TestServers {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

static SHARED: LazyLock<Mutex<TestServers>> = LazyLock::new(|| {
    let arguments = ["--network=host", &*TEST_SERVERS, "node", "servers.ts"];
    let (input, output) = start_for_all_tests("The container of test servers", &arguments);
    let output = BufReader::new(output);
    Mutex::new(TestServers { input, output })
});

fn tell(instruction: &Value) -> Value {
    let mut servers = SHARED.lock().unwrap();
    writeln!(servers.input, "{instruction}").unwrap();
    let mut answer = String::new();
    servers.output.read_line(&mut answer).unwrap();
    serde_json::from_str(&answer).expect("the test servers have stopped")
}

enum Runs {
    WithTheOthers(u64),
    Alone(Container),
}

impl Runs {
    fn tell(&self, what: &str) {
        match self {
            Self::WithTheOthers(port) => _ = tell(&json!({ what: port })),
            Self::Alone(_) => panic!("only a server beside the others can {what}"),
        }
    }
}

pub struct TestServer {
    runs: Runs,
    address: String,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if matches!(self.runs, Runs::WithTheOthers(_)) {
            self.runs.tell("forget");
        }
    }
}

impl TestServer {
    pub async fn start(accounts: &[&str]) -> Self {
        let accounts = accounts
            .iter()
            .map(|account| (key_of(account), json!(account)))
            .collect();
        Self::start_at("127.0.0.1", accounts, json!({})).await
    }

    pub async fn open() -> Self {
        let refuses_any_key = json!({ NO_KEY: "open" });
        Self::start_outside(refuses_any_key, json!({ "asks": true })).await
    }

    pub async fn locked() -> Self {
        Self::start_outside(json!({ key_of("work"): "work" }), json!({ "asks": true })).await
    }

    pub async fn with_key_in(header: &str, accounts: Value) -> Self {
        Self::start_outside(accounts, json!({ "keyHeader": header })).await
    }

    pub async fn old(accounts: &[&str]) -> Self {
        let accounts = accounts.iter();
        let accounts = accounts.map(|account| (key_of(account), json!(account)));
        let settings = json!({ "asks": true, "old": "refuses" });
        Self::start_outside(accounts.collect(), settings).await
    }

    pub async fn open_and_working() -> Self {
        let settings = json!({ "asks": true, "works": true });
        Self::start_outside(json!({ NO_KEY: "open" }), settings).await
    }

    pub async fn old_that(turns_down_the_new_version: &str) -> Self {
        let settings = json!({ "asks": true, "works": true, "old": turns_down_the_new_version });
        Self::start_outside(json!({ NO_KEY: "open" }), settings).await
    }

    pub async fn for_the_official_tests(old: Option<&str>) -> Self {
        let settings = json!({ "official": true, "old": old });
        Self::start_outside(json!({ NO_KEY: "open" }), settings).await
    }

    pub async fn busy(accounts: &[&str], old: Option<&str>) -> Self {
        let accounts = accounts.iter();
        let accounts = accounts.map(|account| (key_of(account), json!(account)));
        let settings = json!({ "asks": true, "works": true, "old": old });
        Self::start_outside(accounts.collect(), settings).await
    }

    pub async fn routing() -> Self {
        Self::routing_by(None).await
    }

    pub async fn routing_by(header: Option<&str>) -> Self {
        let accounts = json!({ NO_KEY: "open", key_of("work"): "work" });
        Self::start_outside(accounts, json!({ "routes": true, "keyHeader": header })).await
    }

    pub async fn on_this_computer(key: bool) -> Self {
        let accounts = if key {
            json!({ key_of("work"): "work" })
        } else {
            json!({ NO_KEY: "open" })
        };
        let settings = json!({ "onlyLocalhost": true });
        Self::start_on_localhost(accounts, settings).await
    }

    pub async fn open_and_working_on_this_computer() -> Self {
        let settings = json!({ "onlyLocalhost": true, "works": true });
        Self::start_on_localhost(json!({ NO_KEY: "open" }), settings).await
    }

    async fn start_on_localhost(accounts: Value, settings: Value) -> Self {
        let mut server = Self::start_at("127.0.0.1", accounts, settings).await;
        server.address = server.address.replace("127.0.0.1", "localhost");
        server
    }

    async fn start_outside(accounts: Value, settings: Value) -> Self {
        Self::start_at(&outside().to_string(), accounts, settings).await
    }

    pub(super) async fn start_at(address: &str, accounts: Value, settings: Value) -> Self {
        let port = port_that_stays_free();
        let start =
            json!({ "port": port, "address": address, "accounts": accounts, "settings": settings });
        Self::started(start)
    }

    pub(super) fn started(start: Value) -> Self {
        let port = start["port"].as_u64().unwrap();
        let address = format!("{}:{port}", start["address"].as_str().unwrap());
        tell(&json!({ "start": start }));
        Self {
            runs: Runs::WithTheOthers(port),
            address,
        }
    }

    pub(super) async fn started_alone(container: Container, address: String) -> Self {
        let server = Self {
            runs: Runs::Alone(container),
            address,
        };
        wait_for("The test server", async || server.try_record().await).await;
        server
    }

    pub fn go_down(&self) {
        self.runs.tell("stop");
    }

    pub fn come_back(&self) {
        self.runs.tell("resume");
    }

    async fn try_record(&self) -> Option<Vec<Request>> {
        self.try_read("record").await
    }

    pub async fn says(&self, tool: &str, annotations: Value) {
        self.set("says", &json!({ tool: annotations })).await;
    }

    pub async fn removes(&self, tool: &str) {
        self.says(tool, Value::Null).await;
    }

    pub async fn stop_answering(&self) {
        self.set("silent", &json!(true)).await;
    }

    pub async fn answer_again(&self) {
        self.set("silent", &json!(false)).await;
    }

    pub async fn answer_after(&self, pause: Duration) {
        self.set("answer-after", &json!(pause.as_millis())).await;
    }

    pub async fn refuse(&self, methods: &[&str]) {
        self.set("refuse-methods", &json!(methods)).await;
    }

    pub async fn answer_calls_with(&self, page: &str) {
        self.set("answer-calls-with", &json!(page)).await;
    }

    pub async fn works_on(&self, texts: &[&str]) {
        wait_for("The work", async || {
            let working: Vec<String> = self.read("working").await;
            let all_arrived = texts.iter().all(|text| working.iter().any(|it| it == text));
            all_arrived.then_some(())
        })
        .await;
    }

    pub async fn report(&self, text: &str, step: u32) {
        self.set("report", &json!({ "text": text, "step": step }))
            .await;
    }

    pub async fn report_for_another_call(&self, text: &str) {
        let other = json!({ "text": text, "step": 1, "token": 4711 });
        self.set("report", &other).await;
    }

    pub async fn finish(&self, text: &str) {
        self.set("end-work", &json!({ "text": text, "worked": true }))
            .await;
    }

    pub async fn fail(&self, text: &str) {
        self.set("end-work", &json!({ "text": text, "worked": false }))
            .await;
    }

    pub async fn did(&self) -> Vec<String> {
        self.read("did").await
    }

    pub async fn told_to_stop(&self) -> Vec<String> {
        self.read("told-to-stop").await
    }

    pub async fn connections_of_others(&self) -> usize {
        let open: usize = self.read("connections").await;
        open - 1
    }

    pub async fn lists_asked_for(&self) -> usize {
        let record = self.record().await;
        let lists = record
            .iter()
            .filter(|request| request.method.as_deref() == Some("tools/list"));
        lists.count()
    }

    pub async fn set(&self, what: &str, value: &Value) {
        let url = format!("http://{}/{what}", self.address);
        let done = reqwest::Client::new().post(url).json(value).send().await;
        assert_eq!(done.unwrap().status(), 200, "{what}");
    }

    pub async fn is_working_on(&self, text: &str) -> bool {
        let working: Vec<String> = self.try_read("working").await.unwrap_or_default();
        working.iter().any(|it| it == text)
    }

    pub async fn try_to(&self, what: &str, value: &Value) {
        let url = format!("http://{}/{what}", self.address);
        let _the_server_may_be_down = reqwest::Client::new().post(url).json(value).send().await;
    }

    pub(super) async fn read<T: DeserializeOwned>(&self, what: &str) -> T {
        let read = self.try_read(what).await;
        read.expect("the test server has stopped")
    }

    async fn try_read<T: DeserializeOwned>(&self, what: &str) -> Option<T> {
        let url = format!("http://{}/{what}", self.address);
        reqwest::get(url).await.ok()?.json().await.ok()
    }

    pub async fn deleted(&self) -> Vec<String> {
        self.read("deleted").await
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.address)
    }

    pub async fn record(&self) -> Vec<Request> {
        self.try_record()
            .await
            .expect("the test server has stopped")
    }

    pub async fn calls(&self) -> Vec<Request> {
        self.record()
            .await
            .into_iter()
            .filter(|request| request.method.as_deref() == Some("tools/call"))
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Call {
    pub login: String,
    pub tool: String,
    pub text: String,
}

impl Call {
    pub fn new(login: &str, tool: &str, text: &str) -> Self {
        Self {
            login: login.into(),
            tool: tool.into(),
            text: text.into(),
        }
    }

    pub fn name(&self) -> String {
        format!("{}__{}", self.login, self.tool)
    }
}

pub fn mistakes(meant: &[Call], record: &[Request]) -> Vec<String> {
    let mut left = record.to_vec();
    let mut mistakes = Vec::new();
    for call in meant {
        let Some(at) = left
            .iter()
            .position(|seen| seen.text.as_ref() == Some(&call.text))
        else {
            mistakes.push(format!("{call:?} never arrived"));
            continue;
        };
        let seen = left.remove(at);
        if seen.account.as_ref() != Some(&call.login) || seen.tool.as_ref() != Some(&call.tool) {
            mistakes.push(format!("{call:?} arrived as {seen:?}"));
        }
    }
    mistakes.extend(left.iter().map(|seen| format!("nobody asked for {seen:?}")));
    mistakes
}
