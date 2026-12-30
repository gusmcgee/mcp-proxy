//! The proxy itself, used from outside like any app would.

use super::*;

/// Sends the requests. Making one takes a while, so calls that each made their own wouldn't really come at once.
pub(super) static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap()
});

/// The backend and its database, and the dashboard if the test uses one.
pub struct Proxy {
    backend: Child,
    pub(super) ports: Ports,
    pub(super) database: Database,
    pub(super) folder: PathBuf,
    dashboard: Option<Container>,
}

/// Where the backend listens, and where the dashboard is.
pub(super) struct Ports {
    pub(super) apps: u16,
    pub(super) api: u16,
    pub(super) dashboard: u16,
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

    /// Gives an app a key for the profile with this URL, straight in the database.
    pub fn key_for(&self, profile_url: &str) -> String {
        let (_, path) = profile_url.split_once("/p/").unwrap();
        let id = path.strip_suffix("/mcp").unwrap();
        let key = key_of(&format!("app-{:016x}", fastrand::u64(..)));
        self.sql(&format!(
            "insert into app_keys (hash, profile_id) values (sha256('{key}'), '{id}')"
        ));
        key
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
        let method = method.parse().unwrap();
        let request = reqwest::Client::new()
            .request(method, self.dashboard() + path)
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
        // It has to ignore a web proxy, which would look names up without our check. Nothing answers at this one.
        .envs(["http_proxy", "https_proxy"].map(|name| (name, "http://127.0.0.1:9")))
        .env_remove("NO_PROXY")
        .env_remove("no_proxy");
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
    pub(super) fn public(&self) -> String {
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
