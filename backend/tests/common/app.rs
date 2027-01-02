use super::*;

const OPENED_IN_THE_BROWSER: &str = "/tmp/opened";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    ClaudeCode,
    Codex,
}

pub struct App {
    kind: Kind,
    computer: Container,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub worked: bool,
    pub text: String,
}

pub struct Running {
    kind: Kind,
    call: Child,
}

impl App {
    pub fn new(kind: Kind, url: &str) -> Self {
        let app = Self {
            kind,
            computer: Container::start(&[
                "--init",
                "--network=host",
                "--env=BROWSER=/test-servers/open.sh",
                &TEST_SERVERS,
                "sleep",
                "infinity",
            ]),
        };
        match kind {
            Kind::ClaudeCode => {
                let add = ["claude", "mcp", "add", "--scope=user", "--transport=http"];
                app.run(&[&add[..], &["proxy", url]].concat())
            }
            // `codex mcp add` also signs in at once.
            Kind::Codex => {
                let settings = format!("[mcp_servers.proxy]\nurl = \"{url}\"");
                let write = r#"mkdir -p ~/.codex && echo "$1" > ~/.codex/config.toml"#;
                app.run(&["sh", "-c", write, "sh", &settings])
            }
        };
        app
    }

    pub async fn signed_in(kind: Kind, url: &str, person: &mut Browser) -> Self {
        let app = Self::new(kind, url);
        app.sign_in(person).await;
        app
    }

    pub async fn signed_in_as(name: &str, kind: Kind, url: &str, person: &mut Browser) -> Self {
        let app = Self::new(kind, url);
        app.approve(person, Some(name)).await;
        app
    }

    pub async fn opens(&self) -> String {
        let mut left_running = self.start_sign_in();
        self.opened(&mut left_running).await
    }

    fn start_sign_in(&self) -> Child {
        let program = match self.kind {
            Kind::ClaudeCode => "claude",
            Kind::Codex => "codex",
        };
        // Claude Code only opens a browser for someone at a terminal.
        let mut command = Command::new("docker");
        command
            .args(["exec", "--tty", &self.computer.0])
            .args([program, "mcp", "login", "proxy"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command.spawn().unwrap()
    }

    async fn opened(&self, sign_in: &mut Child) -> String {
        let page = wait_for("The sign-in page", async || {
            let ended = sign_in.try_wait().unwrap();
            let page = self.read(OPENED_IN_THE_BROWSER);
            assert!(
                page.is_some() || ended.is_none(),
                "{:?} gave up on signing in: {ended:?}",
                self.kind
            );
            page
        })
        .await;
        page.trim().to_owned()
    }

    pub async fn sign_in(&self, person: &mut Browser) {
        self.approve(person, None).await;
    }

    async fn approve(&self, person: &mut Browser, name: Option<&str>) {
        let mut waiting = self.start_sign_in();
        person.go(&self.opened(&mut waiting).await);
        person.see(self.name());
        if let Some(name) = name {
            person.name_app(name);
        }
        person.press("Approve");
        person.back_at_the_app();
        wait_for("The app", async || waiting.try_wait().unwrap()).await;
        let done = waiting.wait_with_output().unwrap();
        assert!(
            done.status.success(),
            "{:?} can't sign in: {done:?}",
            self.kind
        );
        self.run(&["rm", OPENED_IN_THE_BROWSER]);
    }

    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::ClaudeCode => "Claude Code",
            Kind::Codex => "Codex",
        }
    }

    pub fn wants_to_sign_in(&self) -> bool {
        self.read(OPENED_IN_THE_BROWSER).is_some()
    }

    pub fn call(&self, call: &Call) -> Outcome {
        self.begin(call).outcome()
    }

    pub fn begin(&self, call: &Call) -> Running {
        let name = call.name();
        let uses = json!([{ "name": name, "input": { "text": call.text } }]).to_string();
        let call = match self.kind {
            Kind::ClaudeCode => self.start(&["node", "claude.ts", &uses]),
            Kind::Codex => self.start(&["node", "codex.ts", &name, &call.text]),
        };
        Running {
            kind: self.kind,
            call,
        }
    }

    pub async fn call_and_stay(&self, call: &Call) {
        assert_eq!(
            self.kind,
            Kind::Codex,
            "only Codex can stay open without a model"
        );
        let line = format!(
            "node codex.ts '{}' '{}' stay > /tmp/stays",
            call.name(),
            call.text
        );
        docker(&["exec", "--detach", &self.computer.0, "sh", "-c", &line]);
        let result = wait_for("The call", async || self.read("/tmp/stays")).await;
        assert!(codex_result(&result).worked, "{result}");
    }

    pub fn prompts(&self) -> Vec<String> {
        let prompts = self.read("/tmp/prompts").unwrap_or_default();
        prompts
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub async fn prompt(&self) -> String {
        wait_for("The prompt", async || self.prompts().pop()).await
    }

    pub async fn prompt_of(&self, call: &mut Running) -> String {
        wait_for("The prompt", async || {
            let prompt = self.prompts().pop();
            let ended = call.call.try_wait().unwrap();
            assert!(
                prompt.is_some() || ended.is_none(),
                "the call ended without a prompt"
            );
            prompt
        })
        .await
    }

    pub fn forget_prompts(&self) {
        self.run(&["rm", "/tmp/prompts"]);
    }

    pub fn answer(&self, answer: &str) {
        let appear_whole = format!("printf {answer} > /tmp/half && mv /tmp/half /tmp/answer");
        self.run(&["sh", "-c", &appear_whole]);
    }

    pub fn leave(&self, mut call: Running) {
        match self.kind {
            Kind::ClaudeCode => drop(docker(&["kill", &self.computer.0])),
            Kind::Codex => self.answer("leave"),
        }
        call.call.wait().unwrap();
    }

    pub fn token(&self) -> String {
        assert_eq!(self.kind, Kind::ClaudeCode);
        let saved = self.run(&["cat", "/root/.claude/.credentials.json"]);
        let saved: Value = serde_json::from_str(&saved).unwrap();
        let logins = saved["mcpOAuth"].as_object().unwrap();
        let login = logins.values().next().unwrap();
        login["accessToken"].as_str().unwrap().to_owned()
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new("docker");
        command
            .args(["exec", &self.computer.0])
            .args(arguments)
            .stdin(Stdio::null());
        command
    }

    fn run(&self, arguments: &[&str]) -> String {
        super::run(&mut self.command(arguments))
    }

    fn start(&self, arguments: &[&str]) -> Child {
        self.command(arguments)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    fn read(&self, file: &str) -> Option<String> {
        let done = self.command(&["cat", file]).output().unwrap();
        let text = String::from_utf8(done.stdout).unwrap();
        (!text.trim().is_empty()).then_some(text)
    }
}

impl Running {
    pub fn waits(&mut self) -> bool {
        thread::sleep(Duration::from_secs(1));
        self.call.try_wait().unwrap().is_none()
    }

    pub fn outcome(self) -> Outcome {
        let done = self.call.wait_with_output().unwrap();
        let output = String::from_utf8(done.stdout).unwrap();
        let outcome = match self.kind {
            Kind::Codex => codex_result(&output),
            Kind::ClaudeCode => tool_results(&output).pop().unwrap_or_default(),
        };
        println!("{:?}: {outcome:?}", self.kind);
        outcome
    }
}

fn codex_result(line: &str) -> Outcome {
    let answer: Value = serde_json::from_str(line).unwrap_or_default();
    let result = &answer["result"];
    Outcome {
        worked: result["content"].is_array() && result["isError"] != true,
        text: line.trim().to_owned(),
    }
}

pub fn tool_results(output: &str) -> Vec<Outcome> {
    let messages = output
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok());
    messages
        .filter_map(|message| message["message"]["content"].as_array().cloned())
        .flatten()
        .filter(|part| part["type"] == "tool_result")
        .map(|part| Outcome {
            worked: part["is_error"] != true,
            text: part["content"].to_string(),
        })
        .collect()
}
