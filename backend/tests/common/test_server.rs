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
        let settings = json!({ "asks": true, "old": true });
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
        reqwest::get(format!("http://{}/record", self.address))
            .await
            .ok()?
            .json()
            .await
            .ok()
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

    pub async fn set(&self, what: &str, value: &Value) {
        let url = format!("http://{}/{what}", self.address);
        let done = reqwest::Client::new()
            .post(url)
            .json(value)
            .send()
            .await
            .unwrap();
        assert_eq!(done.status(), 200, "{what}");
    }

    pub(super) async fn read<T: DeserializeOwned>(&self, what: &str) -> T {
        let url = format!("http://{}/{what}", self.address);
        reqwest::get(url).await.unwrap().json().await.unwrap()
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
