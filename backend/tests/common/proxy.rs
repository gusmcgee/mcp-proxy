use super::*;
use reqwest::Response;
use sqlx::PgConnection;
use std::collections::BTreeSet;

pub(super) static CLIENT_FOR_CALLS_AT_ONCE: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap()
});

pub struct Proxy {
    backend: Child,
    forwarder: Forwarder,
    pub(super) ports: Ports,
    pub(super) database: Database,
    pub(super) folder: PathBuf,
    dashboard: Option<Container>,
}

pub(super) struct Ports {
    pub(super) apps: u16,
    pub(super) api: u16,
    pub(super) dashboard: u16,
}

impl Proxy {
    pub async fn start(server: &TestServer, logins: &[Login], profile: &[&str]) -> Self {
        Self::start_with(&Self::setup(server, logins, profile)).await
    }

    pub fn setup(server: &TestServer, logins: &[Login], profile: &[&str]) -> Value {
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
        json!({ "logins": logins, "profiles": profiles })
    }

    pub async fn start_with(setup: &Value) -> Self {
        Self::start_on(empty_database().await, setup).await
    }

    pub async fn start_on(database: Database, setup: &Value) -> Self {
        Self::start_filled(database, setup, None).await
    }

    pub async fn start_trusting(setup: &Value, certificates: Option<&str>) -> Self {
        Self::start_filled(empty_database().await, setup, certificates).await
    }

    async fn start_filled(database: Database, setup: &Value, certificates: Option<&str>) -> Self {
        Self::start_new(database, |database, folder| {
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

    pub async fn start_empty() -> Self {
        Self::start_empty_on(empty_database().await).await
    }

    pub async fn start_empty_on(database: Database) -> Self {
        let built_before_anything_starts = &*DASHBOARD;
        let mut proxy = Self::start_new(database, |_, _| ()).await;
        proxy.dashboard = Some(Container::start(&[
            "--network=host",
            &format!("--env=LISTEN=:{}", proxy.ports.dashboard),
            &format!("--env=BACKEND=127.0.0.1:{}", proxy.ports.api),
            built_before_anything_starts,
        ]));
        wait_for("The dashboard", async || {
            let page = reqwest::get(proxy.dashboard()).await.ok()?;
            page.status().is_success().then_some(())
        })
        .await;
        proxy
    }

    async fn start_new(database: Database, fill: impl FnOnce(&Database, &Path)) -> Self {
        let folder = env::temp_dir().join(format!("mcp-trunk-{}", database.id()));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("key"), [7; 32]).unwrap();
        fill(&database, &folder);
        let ports = Ports {
            apps: port_that_stays_free(),
            api: port_that_stays_free(),
            dashboard: port_that_stays_free(),
        };
        Self {
            backend: start_backend(&database, &folder, &ports).await,
            forwarder: Forwarder::start_at(localhost_socket(&folder)).await,
            ports,
            database,
            folder,
            dashboard: None,
        }
    }

    pub async fn restart(&mut self) {
        self.backend.kill().unwrap();
        self.backend.wait().unwrap();
        self.stop_database();
        self.start_database().await;
        self.backend = start_backend(&self.database, &self.folder, &self.ports).await;
    }

    pub fn ask_to_stop(&self) {
        let pid = self.backend.id().to_string();
        run(Command::new("kill").args(["-TERM", &pid]));
    }

    pub async fn stopped(&mut self) {
        wait_for("The end of the backend", async || {
            self.backend.try_wait().unwrap()
        })
        .await;
    }

    pub async fn stop_forwarder(&mut self) {
        self.forwarder.ask_to_stop();
        self.forwarder.stopped().await;
    }

    pub async fn start_forwarder(&mut self) {
        self.forwarder.start_again().await;
    }

    pub async fn stop_like_docker(&mut self) -> Duration {
        let start = Instant::now();
        self.forwarder.ask_to_stop();
        self.ask_to_stop();
        self.stopped().await;
        self.forwarder.stopped().await;
        start.elapsed()
    }

    pub async fn start_all_again(&mut self) {
        self.forwarder.start_again().await;
        self.start_again().await;
    }

    pub async fn kill_and_start_again(&mut self) {
        self.backend.kill().unwrap();
        self.backend.wait().unwrap();
        self.start_again().await;
    }

    pub async fn start_again(&mut self) {
        self.backend = start_backend(&self.database, &self.folder, &self.ports).await;
    }

    pub fn wait_an_hour(&self) {
        self.wait(3601);
    }

    pub fn dashboard(&self) -> String {
        format!("http://localhost:{}", self.ports.dashboard)
    }

    pub fn code(&self) -> String {
        let logs = self.logs();
        let (_, rest) = logs
            .rsplit_once("The one-time code for the dashboard is ")
            .unwrap_or_else(|| panic!("no code in the log:\n{logs}"));
        rest.split_whitespace().next().unwrap().to_owned()
    }

    pub fn stop_database(&self) {
        self.database.stop();
    }

    pub async fn start_database(&self) {
        self.database.start().await;
    }

    pub fn sql(&self, statement: &str) {
        self.database.sql(statement);
    }

    pub fn sql_in_the_background(&self, statement: &str) -> tokio::task::JoinHandle<()> {
        let mut psql = self.database.psql(statement);
        tokio::task::spawn_blocking(move || {
            run(&mut psql);
        })
    }

    pub fn turn_off(&self, profile: &str, login: &str, tool: &str) {
        self.sql(&format!(
            "insert into tools_off (profile_id, login_id, tool)
             select '{profile}', id, '{tool}' from logins where label = '{login}'
             on conflict do nothing"
        ));
    }

    pub fn block(&self, table: &str, time: Duration) -> thread::JoinHandle<()> {
        let lock = format!(
            "begin; lock table {table}; select pg_sleep({}); commit",
            time.as_secs_f32()
        );
        let mut psql = self.database.psql(&lock);
        let blocked = thread::spawn(move || {
            run(&mut psql);
        });
        let wait_until_locked = format!(
            "do $$ begin
               while not exists (
                 select from pg_locks
                 where database = (select oid from pg_database where datname = current_database())
                   and relation = '{table}'::regclass and mode = 'AccessExclusiveLock' and granted
               ) loop perform pg_sleep(0.05); end loop;
             end $$"
        );
        self.sql(&wait_until_locked);
        blocked
    }

    pub fn url(&self) -> String {
        format!("{}/p/{PROFILE}/mcp", self.ports.public())
    }

    pub fn key_for(&self, profile_url: &str) -> String {
        let (_, path) = profile_url.split_once("/p/").unwrap();
        let id = path.strip_suffix("/mcp").unwrap();
        let key = key_of(&format!("app-{:016x}", fastrand::u64(..)));
        self.sql(&format!(
            "insert into app_keys (hash, profile_id) values (sha256('{key}'), '{id}')"
        ));
        key
    }

    pub fn healthy(&self) -> bool {
        let mut health = program("backend", &self.database, &self.folder);
        let done = health
            .arg("health")
            .env("LISTEN", self.ports.listen())
            .output();
        done.unwrap().status.success()
    }

    pub fn logs(&self) -> String {
        fs::read_to_string(self.folder.join("log")).unwrap() + &self.database.logs()
    }

    pub async fn lock(&self, table: &str) -> PgConnection {
        self.database.lock(table).await
    }

    pub async fn saved_calls(&self) -> Vec<Value> {
        self.database.calls().await
    }

    pub async fn ended_calls(&self, count: usize) -> Vec<Value> {
        wait_for("The end of every call in the database", async || {
            let calls = self.saved_calls().await;
            let ended = calls.iter().filter(|call| call["outcome"].is_string());
            (ended.count() == count).then_some(calls)
        })
        .await
    }

    pub fn stored(&self) -> String {
        self.database.stored()
    }

    pub fn sealed(&self) -> BTreeSet<String> {
        let stored = self.stored();
        let words = stored.split_whitespace();
        words
            .filter_map(|word| word.strip_prefix(r"\\x"))
            .map(str::to_owned)
            .collect()
    }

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

    pub async fn send_with(
        &self,
        headers: &[(&str, &str)],
        method: &str,
        parameters: Value,
    ) -> Reply {
        Self::send_to(&self.url(), headers, method, parameters).await
    }

    pub async fn send_to(
        url: &str,
        headers: &[(&str, &str)],
        method: &str,
        parameters: Value,
    ) -> Reply {
        let sent = Self::try_send_to(url, headers, method, parameters).await;
        let response = sent.expect("the proxy didn't answer");
        let status = response.status();
        let text = response.text().await.unwrap();
        let last_event = text
            .lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .next_back();
        let answer = last_event.unwrap_or(&text);
        Reply {
            status,
            message: serde_json::from_str(answer).unwrap_or_default(),
            text,
        }
    }

    pub async fn try_send_to(
        url: &str,
        headers: &[(&str, &str)],
        method: &str,
        mut parameters: Value,
    ) -> reqwest::Result<Response> {
        let about_the_app = json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": { "name": "test", "version": "1.0.0" },
            "io.modelcontextprotocol/clientCapabilities": { "elicitation": {} },
        });
        for (name, value) in about_the_app.as_object().unwrap() {
            parameters["_meta"][name] = value.clone();
        }
        let mut request = CLIENT_FOR_CALLS_AT_ONCE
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
        request.json(&message).send().await
    }

    pub async fn tools_of(url: &str, token: &str) -> Vec<String> {
        let reply = Self::list_tools(url, token).await;
        let tools = reply.message["result"]["tools"].as_array();
        let mut names: Vec<_> = tools
            .unwrap_or_else(|| panic!("no tools: {reply:?}"))
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    pub async fn call_at(url: &str, token: &str, call: &Call) -> Reply {
        let authorization = format!("Bearer {token}");
        let headers = [("authorization", &*authorization)];
        let parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
        Self::send_to(url, &headers, "tools/call", parameters).await
    }

    pub async fn list_tools(url: &str, token: &str) -> Reply {
        let authorization = format!("Bearer {token}");
        let headers = [("authorization", &*authorization)];
        Self::send_to(url, &headers, "tools/list", json!({})).await
    }

    pub async fn ask(&self, method: &str, path: &str, body: &Value) -> Reply {
        self.ask_with(HeaderMap::new(), method, path, body).await
    }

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

    pub async fn call(&self, call: &Call) -> Reply {
        let parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
        self.send(Some(&format!("Bearer {APP_KEY}")), "tools/call", parameters)
            .await
    }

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
            .map(|outcome| outcome.worked)
            .collect()
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        if thread::panicking() {
            println!(
                "What the proxy and its database logged, which goes away now:\n{}",
                self.logs()
            );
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
    pub text: String,
}

impl Reply {
    pub fn worked(&self) -> bool {
        self.message["result"]["content"].is_array() && self.message["result"]["isError"] != true
    }
}

const WEB_PROXY_THAT_SKIPS_THE_ADDRESS_CHECK: &str = "http://127.0.0.1:9";

fn localhost_socket(folder: &Path) -> PathBuf {
    folder.join("localhost")
}

pub fn program(name: &str, database: &Database, folder: &Path) -> Command {
    let path = env::var(format!("CARGO_BIN_EXE_{name}"))
        .unwrap_or_else(|_| panic!("the program `{name}` doesn't exist yet"));
    let mut program = Command::new(path);
    program
        .env("DATABASE_URL", database.url())
        .env("KEY_FILE", folder.join("key"))
        .env("LOCALHOST_SOCKET", localhost_socket(folder))
        .env("http_proxy", WEB_PROXY_THAT_SKIPS_THE_ADDRESS_CHECK)
        .env("https_proxy", WEB_PROXY_THAT_SKIPS_THE_ADDRESS_CHECK)
        .env_remove("NO_PROXY")
        .env_remove("no_proxy");
    let certificates = folder.join("certificates");
    if certificates.exists() {
        // Cargo can set SSL_CERT_DIR, which adds the system's certificates.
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

    pub(super) fn public(&self) -> String {
        format!("http://localhost:{}", self.apps)
    }
}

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
        .env("TEST_RUNNING_CLOCK", folder.join("running-clock"))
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
