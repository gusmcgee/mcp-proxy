use super::*;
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

pub struct TestServer {
    port: u64,
    address: String,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        tell(&json!({ "stop": self.port }));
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

    pub async fn routing() -> Self {
        let accounts = json!({ NO_KEY: "open", key_of("work"): "work" });
        Self::start_outside(accounts, json!({ "routes": true })).await
    }

    async fn start_outside(accounts: Value, settings: Value) -> Self {
        Self::start_at(&outside().to_string(), accounts, settings).await
    }

    pub(super) async fn start_at(address: &str, accounts: Value, settings: Value) -> Self {
        let start = json!({ "address": address, "accounts": accounts, "settings": settings });
        let port = tell(&json!({ "start": start }))["port"].as_u64().unwrap();
        Self {
            port,
            address: format!("{address}:{port}"),
        }
    }

    async fn try_record(&self) -> Option<Vec<Request>> {
        reqwest::get(format!("http://{}/record", self.address))
            .await
            .ok()?
            .json()
            .await
            .ok()
    }

    pub async fn deleted(&self) -> Vec<String> {
        let url = format!("http://{}/deleted", self.address);
        reqwest::get(url).await.unwrap().json().await.unwrap()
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
