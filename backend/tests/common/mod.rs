//! Starts everything a test needs, and uses the proxy from outside like any app would.
//! The test server's own record is the judge. What the proxy or Claude Code reports proves nothing.
//!
//! What this expects from the programs, before any page exists to set things up:
//! - `backend` reads DATABASE_URL, KEY_FILE (32 bytes) and LISTEN, and logs "listening on ADDRESS" once it's ready.
//! - `seed` reads the first two, and {"logins": [{label, url, key}], "profiles": [{id, logins, key}]} on its input.
//!   It isn't part of the app. A profile's key is the one that its app uses.
//! - A profile's URL is PUBLIC_ADDRESS/p/ID/mcp.
//!
//! From step 2 on, `backend` also reads:
//! - PUBLIC_ADDRESS, what apps use, without a path. DASHBOARD_PORT, the dashboard's port on the same host.
//! - LISTEN_DASHBOARD, where it serves `/api` for the dashboard's web server and nobody else.
//! - TEST_CLOCK, in debug builds only: a file with the number of seconds to add to the time, read at every use.
//!
//! As long as there's no password, it logs "The one-time code for the dashboard is CODE" at each start.
//! The image from `dashboard/` reads LISTEN and BACKEND, the address of LISTEN_DASHBOARD.
#![allow(dead_code, unused_imports)] // Each test file uses a part of this.

mod api;
mod app;
mod browser;
pub mod old_app;
mod other_program;
mod session;

pub use app::*;
pub use browser::*;
pub use other_program::*;
pub use session::*;

use reqwest::{StatusCode, header::HeaderMap};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    env, fs,
    net::{IpAddr, TcpListener, UdpSocket},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::LazyLock,
    thread,
    time::{Duration, Instant},
};

const POSTGRES: &str =
    "postgres:18-alpine@sha256:8b91ad9fee480dd9c050dd82285299bd6922db2a7cf19afb00fdb936ec561ce5";

const DOCKER_HINT: &str =
    "If Docker isn't running, start it. In a cloud thread: dockerd > /tmp/dockerd.log 2>&1 &";

/// The profile that the tests use, and its one app's key.
pub const PROFILE: &str = "k3v9x2m7q4";
pub const APP_KEY: &str = "made-up-key-app";
/// The key of another profile, which holds every login that a test leaves out of the first one.
pub const OTHER_APP_KEY: &str = "made-up-key-other-app";

/// Every made-up key contains the first of these. The others are how it looks as hex and as base64.
pub const MARKERS: [&str; 3] = [
    "made-up-key-",
    "6d6164652d75702d6b65792d",
    "bWFkZS11cC1rZXkt",
];

/// The made-up key of the account with this name.
pub fn key_of(account: &str) -> String {
    format!("made-up-key-{account}")
}

/// The same numbers on every run, unless TEST_SEED is set. A failed test shows the seed.
pub fn random() -> fastrand::Rng {
    let seed = env::var("TEST_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(1);
    println!("TEST_SEED={seed}");
    fastrand::Rng::with_seed(seed)
}

/// Runs a command to its end and returns what it printed.
fn run(command: &mut Command) -> String {
    let done = command
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("{command:?}: {error}"));
    let error = String::from_utf8_lossy(&done.stderr);
    assert!(
        done.status.success(),
        "{command:?} failed:\n{error}\n{DOCKER_HINT}"
    );
    String::from_utf8(done.stdout).unwrap()
}

fn docker(arguments: &[&str]) -> String {
    run(Command::new("docker").args(arguments))
        .trim()
        .to_owned()
}

/// Repeats `attempt` until it returns something.
pub async fn wait_for<T>(what: &str, mut attempt: impl AsyncFnMut() -> Option<T>) -> T {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if let Some(found) = attempt().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} didn't start within 30 seconds")
}

/// A container that goes away with the test.
struct Container(String);

impl Container {
    fn start(arguments: &[&str]) -> Self {
        Self(docker(&[&["run", "--detach"], arguments].concat()))
    }

    /// The address on this machine that leads to `port` in the container.
    fn address(&self, port: u16) -> String {
        docker(&["port", &self.0, &port.to_string()])
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "--force", "--volumes", &self.0])
            .output();
    }
}

/// The image with the test server, Claude Code and Codex. Docker builds each image once and then only compares the files.
static TEST_SERVERS: LazyLock<String> = LazyLock::new(|| build("test-servers", &[]));
static BROWSER: LazyLock<String> = LazyLock::new(|| build("test-servers", &["--target=browser"]));
static DASHBOARD: LazyLock<String> = LazyLock::new(|| build("dashboard", &[]));

/// Builds the image of one of the repository's folders.
fn build(folder: &str, arguments: &[&str]) -> String {
    let mut build = Command::new("docker");
    build.args([
        "build",
        "--quiet",
        "--network",
        "host",
        "--build-arg",
        "HTTPS_PROXY",
    ]);
    if let Ok(certificates) = env::var("NODE_EXTRA_CA_CERTS") {
        build.arg(format!("--secret=id=ca,src={certificates}"));
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(folder);
    run(build.args(arguments).arg(folder)).trim().to_owned()
}

/// An address of this machine that isn't `localhost`.
pub fn outside() -> IpAddr {
    // This only asks the system which of its addresses it would use. It sends nothing.
    let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
    socket
        .connect("192.0.2.1:9")
        .expect("this machine has no network");
    socket.local_addr().unwrap().ip()
}

/// A port that nobody uses. The system gives these to nobody by itself, so it's still free after a restart.
fn free_port() -> u16 {
    loop {
        let port = fastrand::u16(10_000..30_000);
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// One request that reached the test server. Without an account, its key was wrong or missing.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Request {
    pub account: Option<String>,
    pub method: Option<String>,
    pub tool: Option<String>,
    pub text: Option<String>,
}

pub struct TestServer {
    container: Container,
    address: String,
}

impl TestServer {
    pub async fn start(accounts: &[&str]) -> Self {
        let accounts = accounts
            .iter()
            .map(|account| (key_of(account), json!(account)))
            .collect();
        Self::start_at("127.0.0.1", accounts, "ASKS=").await
    }

    /// One that needs no sign-in, at an address that isn't `localhost`. It also has the tool `delete`, which asks first.
    /// Whoever sends it a key is refused, so it notices an app's access that is passed on to it.
    pub async fn open() -> Self {
        Self::start_outside(json!({ "": "open" }), "ASKS=1").await
    }

    /// One at an address like that which needs a key.
    pub async fn locked() -> Self {
        Self::start_outside(json!({ key_of("work"): "work" }), "ASKS=1").await
    }

    /// One at an address like that with the tool `route`, which wants its parameter `region` as a header too. It has the
    /// account `work`, and one that needs no key.
    pub async fn routing() -> Self {
        let accounts = json!({ "": "open", key_of("work"): "work" });
        Self::start_outside(accounts, "ROUTES=1").await
    }

    async fn start_outside(accounts: Value, setting: &str) -> Self {
        Self::start_at(&outside().to_string(), accounts, setting).await
    }

    async fn start_at(address: &str, accounts: Value, setting: &str) -> Self {
        let container = Container::start(&[
            &format!("--publish={address}::8000"),
            &format!("--env=ACCOUNTS={accounts}"),
            &format!("--env={setting}"),
            &TEST_SERVERS,
        ]);
        let server = Self {
            address: container.address(8000),
            container,
        };
        wait_for("The test server", async || server.try_record().await).await;
        server
    }

    async fn try_record(&self) -> Option<Vec<Request>> {
        reqwest::get(format!("http://{}/record", self.address))
            .await
            .ok()?
            .json()
            .await
            .ok()
    }

    /// What its tool `delete` has deleted.
    pub async fn deleted(&self) -> Vec<String> {
        let url = format!("http://{}/deleted", self.address);
        reqwest::get(url).await.unwrap().json().await.unwrap()
    }

    /// Its MCP address.
    pub fn url(&self) -> String {
        format!("http://{}/mcp", self.address)
    }

    /// Every request so far, in order.
    pub async fn record(&self) -> Vec<Request> {
        self.try_record()
            .await
            .expect("the test server has stopped")
    }

    /// Only the tool calls.
    pub async fn calls(&self) -> Vec<Request> {
        self.record()
            .await
            .into_iter()
            .filter(|request| request.method.as_deref() == Some("tools/call"))
            .collect()
    }
}

/// A call as a test meant it: this tool, with this text, through this login.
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

/// Everything in the record that isn't as meant. Each call has to be there once, from its login's account.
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

/// A login to put in the database: its label, and the account whose key it holds.
pub struct Login {
    pub label: &'static str,
    pub account: &'static str,
}

/// Logins that each hold their own account's key.
pub fn logins(labels: &[&'static str]) -> Vec<Login> {
    labels
        .iter()
        .map(|label| Login {
            label,
            account: label,
        })
        .collect()
}

/// A Postgres of its own, which goes away with the test.
pub struct Database {
    container: Container,
    port: u16,
}

/// A database with nothing in it, not even tables.
pub async fn empty_database() -> Database {
    let port = free_port();
    let container = Container::start(&[
        &format!("--publish=127.0.0.1:{port}:5432"),
        "--env=POSTGRES_PASSWORD=postgres",
        POSTGRES,
    ]);
    let database = Database { container, port };
    database.wait().await;
    database
}

impl Database {
    fn id(&self) -> &str {
        &self.container.0
    }

    pub fn url(&self) -> String {
        format!(
            "postgres://postgres:postgres@127.0.0.1:{}/postgres",
            self.port
        )
    }

    /// Runs SQL without going through any of our own code.
    pub fn sql(&self, statement: &str) {
        run(&mut self.psql(statement));
    }

    fn psql(&self, statement: &str) -> Command {
        let mut psql = Command::new("docker");
        psql.args(["exec", self.id(), "psql", "--username=postgres"])
            .args(["--set=ON_ERROR_STOP=1", "--command", statement]);
        psql
    }

    /// Everything it holds.
    pub fn stored(&self) -> String {
        docker(&["exec", self.id(), "pg_dumpall", "--username=postgres"])
    }

    async fn wait(&self) {
        // While it sets itself up, it answers on its socket but not on the network yet.
        wait_for("Postgres", async || {
            let ready = [
                "exec",
                self.id(),
                "pg_isready",
                "--host=127.0.0.1",
                "--username=postgres",
            ];
            Command::new("docker")
                .args(ready)
                .output()
                .unwrap()
                .status
                .success()
                .then_some(())
        })
        .await;
    }
}

/// Sends the requests. Making one takes a while, so calls that each made their own wouldn't really come at once.
static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap()
});

/// The backend and its database, and the dashboard if the test uses one.
pub struct Proxy {
    backend: Child,
    ports: Ports,
    database: Database,
    folder: PathBuf,
    dashboard: Option<Container>,
}

/// Where the backend listens, and where the dashboard is.
struct Ports {
    apps: u16,
    api: u16,
    dashboard: u16,
}

impl Proxy {
    /// The logins named in `profile` go in the profile, the others only in another one.
    pub async fn start(server: &TestServer, logins: &[Login], profile: &[&str]) -> Self {
        let others: Vec<_> = logins
            .iter()
            .map(|login| login.label)
            .filter(|label| !profile.contains(label))
            .collect();
        let logins: Vec<_> = logins
            .iter()
            .map(|login| {
                json!({ "label": login.label, "url": server.url(), "key": key_of(login.account) })
            })
            .collect();
        let profiles = json!([
            { "id": PROFILE, "logins": profile, "key": APP_KEY },
            { "id": "another1", "logins": others, "key": OTHER_APP_KEY },
        ]);
        Self::start_with(&json!({ "logins": logins, "profiles": profiles })).await
    }

    /// Starts with this input for `seed`.
    pub async fn start_with(setup: &Value) -> Self {
        Self::start_trusting(setup, None).await
    }

    /// Starts on a system that has these certificates, as one text, instead of the ones that are really there.
    pub async fn start_trusting(setup: &Value, certificates: Option<&str>) -> Self {
        Self::start_new(|database, folder| {
            if let Some(certificates) = certificates {
                fs::write(folder.join("certificates"), certificates).unwrap();
            }
            fs::write(folder.join("setup.json"), setup.to_string()).unwrap();
            let done = program("seed", database, folder)
                .stdin(fs::File::open(folder.join("setup.json")).unwrap())
                .output()
                .unwrap();
            assert!(
                done.status.success(),
                "seed failed: {}",
                String::from_utf8_lossy(&done.stderr)
            );
        })
        .await
    }

    /// Starts as on the first day, with a dashboard and nothing in the database.
    pub async fn start_empty() -> Self {
        // First, so nothing has to stop when it can't be built.
        let image = &*DASHBOARD;
        let mut proxy = Self::start_new(|_, _| ()).await;
        proxy.dashboard = Some(Container::start(&[
            "--network=host",
            &format!("--env=LISTEN=:{}", proxy.ports.dashboard),
            &format!("--env=BACKEND=127.0.0.1:{}", proxy.ports.api),
            image,
        ]));
        wait_for("The dashboard", async || {
            let page = reqwest::get(proxy.dashboard()).await.ok()?;
            page.status().is_success().then_some(())
        })
        .await;
        proxy
    }

    async fn start_new(fill: impl FnOnce(&Database, &Path)) -> Self {
        let database = empty_database().await;
        let folder = env::temp_dir().join(format!("mcp-proxy-{}", database.id()));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("key"), [7; 32]).unwrap();
        fill(&database, &folder);
        let ports = Ports {
            apps: free_port(),
            api: free_port(),
            dashboard: free_port(),
        };
        Self {
            backend: start_backend(&database, &folder, &ports).await,
            ports,
            database,
            folder,
            dashboard: None,
        }
    }

    /// Stops the backend and the database without warning, and starts them again.
    pub async fn restart(&mut self) {
        self.backend.kill().unwrap();
        self.backend.wait().unwrap();
        self.stop_database();
        self.start_database().await;
        self.backend = start_backend(&self.database, &self.folder, &self.ports).await;
    }

    /// Makes the backend believe that this much more time has passed.
    pub fn wait_an_hour(&self) {
        let clock = self.folder.join("clock");
        let already = fs::read_to_string(&clock).unwrap_or("0".into());
        let seconds = already.parse::<u64>().unwrap() + 3601;
        fs::write(clock, seconds.to_string()).unwrap();
    }

    /// The dashboard's address.
    pub fn dashboard(&self) -> String {
        format!("http://localhost:{}", self.ports.dashboard)
    }

    /// The one-time code for the first visit.
    pub fn code(&self) -> String {
        let logs = self.logs();
        let (_, rest) = logs
            .rsplit_once("The one-time code for the dashboard is ")
            .unwrap_or_else(|| panic!("no code in the log:\n{logs}"));
        rest.split_whitespace().next().unwrap().to_owned()
    }

    pub fn stop_database(&self) {
        docker(&["kill", self.database.id()]);
    }

    pub async fn start_database(&self) {
        docker(&["start", self.database.id()]);
        self.database.wait().await;
    }

    pub fn sql(&self, statement: &str) {
        self.database.sql(statement);
    }

    /// Keeps everyone else from reading this table for so long, starting when this returns.
    pub fn block(&self, table: &str, time: Duration) -> thread::JoinHandle<()> {
        let lock = format!(
            "begin; lock table {table}; select pg_sleep({}); commit",
            time.as_secs_f32()
        );
        let mut psql = self.database.psql(&lock);
        let blocked = thread::spawn(move || {
            run(&mut psql);
        });
        self.sql(&format!(
            "do $$ begin
               while not exists (
                 select from pg_locks
                 where relation = '{table}'::regclass and mode = 'AccessExclusiveLock' and granted
               ) loop perform pg_sleep(0.05); end loop;
             end $$"
        ));
        blocked
    }

    pub fn url(&self) -> String {
        format!("{}/p/{PROFILE}/mcp", self.ports.public())
    }

    /// Whether `backend health` finds nothing wrong.
    pub fn healthy(&self) -> bool {
        let mut health = program("backend", &self.database, &self.folder);
        let done = health
            .arg("health")
            .env("LISTEN", self.ports.listen())
            .output();
        done.unwrap().status.success()
    }

    /// Everything the backend and the database have logged.
    pub fn logs(&self) -> String {
        let database = Command::new("docker")
            .args(["logs", self.database.id()])
            .output()
            .unwrap();
        fs::read_to_string(self.folder.join("log")).unwrap()
            + &String::from_utf8_lossy(&database.stderr)
    }

    /// Everything the database holds.
    pub fn stored(&self) -> String {
        self.database.stored()
    }

    /// Sends one MCP request with exactly this header, as an app on the newest version would.
    pub async fn send(
        &self,
        authorization: Option<&str>,
        method: &str,
        parameters: Value,
    ) -> Reply {
        let headers: Vec<_> = authorization
            .map(|value| ("authorization", value))
            .into_iter()
            .collect();
        self.send_with(&headers, method, parameters).await
    }

    /// Sends one MCP request with these headers besides the usual ones.
    pub async fn send_with(
        &self,
        headers: &[(&str, &str)],
        method: &str,
        parameters: Value,
    ) -> Reply {
        Self::send_to(&self.url(), headers, method, parameters).await
    }

    /// The same, to the profile with this URL.
    pub async fn send_to(
        url: &str,
        headers: &[(&str, &str)],
        method: &str,
        parameters: Value,
    ) -> Reply {
        let mut parameters = parameters;
        parameters["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1.0.0" },
            "io.modelcontextprotocol/clientCapabilities": { "elicitation": {} },
        });
        let mut request = CLIENT
            .post(url)
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2026-07-28")
            .header("mcp-method", method);
        if let Some(name) = parameters["name"].as_str() {
            request = request.header("mcp-name", name);
        }
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": parameters });
        let response = request
            .json(&message)
            .send()
            .await
            .expect("the proxy didn't answer");
        let status = response.status();
        let text = response.text().await.unwrap();
        // The answer is JSON, or the last event of a stream.
        let answer = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .next_back()
            .unwrap_or(&text);
        Reply {
            status,
            message: serde_json::from_str(answer).unwrap_or_default(),
            text,
        }
    }

    /// Asks for the tools of the profile with this URL, with an app's access.
    pub async fn list_tools(url: &str, token: &str) -> Reply {
        let authorization = format!("Bearer {token}");
        let headers = [("authorization", &*authorization)];
        Self::send_to(url, &headers, "tools/list", json!({})).await
    }

    /// Sends a request to the dashboard without its page, from someone who isn't signed in.
    pub async fn ask(&self, method: &str, path: &str, body: &Value) -> Reply {
        self.ask_with(HeaderMap::new(), method, path, body).await
    }

    /// The same, with these headers too.
    pub async fn ask_with(
        &self,
        headers: HeaderMap,
        method: &str,
        path: &str,
        body: &Value,
    ) -> Reply {
        let method = method.parse().unwrap();
        let request = reqwest::Client::new()
            .request(method, self.dashboard() + path)
            .headers(headers)
            .header("origin", self.dashboard())
            .json(body);
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        Reply {
            status,
            message: serde_json::from_str(&text).unwrap_or_default(),
            text,
        }
    }

    /// Makes a call with the app's own key.
    pub async fn call(&self, call: &Call) -> Reply {
        let parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
        self.send(Some(&format!("Bearer {APP_KEY}")), "tools/call", parameters)
            .await
    }

    /// The names of the tools that an app sees.
    pub async fn tools(&self) -> Vec<String> {
        let reply = self
            .send(Some(&format!("Bearer {APP_KEY}")), "tools/list", json!({}))
            .await;
        let tools = reply.message["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tools: {reply:?}"));
        tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Has the real Claude Code make these calls in one go, and returns whether it says that each went well.
    pub fn claude_code(&self, calls: &[Call]) -> Vec<bool> {
        let uses: Vec<_> = calls
            .iter()
            .map(|call| json!({ "name": call.name(), "input": { "text": call.text } }))
            .collect();
        let output = docker(&[
            "run",
            "--rm",
            "--network=host",
            &TEST_SERVERS,
            "node",
            "claude.ts",
            &json!(uses).to_string(),
            &self.url(),
            APP_KEY,
        ]);
        tool_results(&output)
            .into_iter()
            .map(|(worked, _)| worked)
            .collect()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        // The reason is often only in the log, which goes away with the test.
        if thread::panicking() {
            println!("What the proxy and its database logged:\n{}", self.logs());
        }
        let _ = self.backend.kill();
        let _ = self.backend.wait();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub message: Value,
    /// The answer as it came.
    pub text: String,
}

impl Reply {
    pub fn worked(&self) -> bool {
        self.message["result"]["content"].is_array() && self.message["result"]["isError"] != true
    }
}

/// One of the backend's programs, set up for this database.
pub fn program(name: &str, database: &Database, folder: &Path) -> Command {
    // Asked for while running, so the tests also compile before the program exists.
    let path = env::var(format!("CARGO_BIN_EXE_{name}"))
        .unwrap_or_else(|_| panic!("the program `{name}` doesn't exist yet"));
    let mut program = Command::new(path);
    program
        .env("DATABASE_URL", database.url())
        .env("KEY_FILE", folder.join("key"))
        // Every test server is on this machine, where the proxy of a cloud thread can't reach it.
        // The first is for names, the second for numbers.
        .env("NO_PROXY", "*,0.0.0.0/0");
    let certificates = folder.join("certificates");
    if certificates.exists() {
        // Cargo can set the second one, which would add the real ones.
        program
            .env("SSL_CERT_FILE", certificates)
            .env_remove("SSL_CERT_DIR");
    }
    program
}

impl Ports {
    fn listen(&self) -> String {
        format!("127.0.0.1:{}", self.apps)
    }

    /// What apps use.
    fn public(&self) -> String {
        format!("http://localhost:{}", self.apps)
    }
}

/// Returns the program once it says that it listens.
async fn start_backend(database: &Database, folder: &Path, ports: &Ports) -> Child {
    let log = fs::File::options()
        .create(true)
        .append(true)
        .open(folder.join("log"))
        .unwrap();
    let start = log.metadata().unwrap().len() as usize;
    let mut backend = program("backend", database, folder)
        .env("LISTEN", ports.listen())
        .env("LISTEN_DASHBOARD", format!("127.0.0.1:{}", ports.api))
        .env("PUBLIC_ADDRESS", ports.public())
        .env("DASHBOARD_PORT", ports.dashboard.to_string())
        .env("TEST_CLOCK", folder.join("clock"))
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    wait_for("The backend", async || {
        let log = fs::read_to_string(folder.join("log")).unwrap();
        if let Some(status) = backend.try_wait().unwrap() {
            panic!("the backend stopped with {status}:\n{log}");
        }
        log[start..].contains("listening on").then_some(())
    })
    .await;
    backend
}
