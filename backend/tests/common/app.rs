//! The real Claude Code and Codex, each on a computer of its own. They get a profile's URL and nothing else.

use super::*;
use std::thread;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    ClaudeCode,
    Codex,
}

pub struct App {
    kind: Kind,
    computer: Container,
}

/// What an app says came of its call.
#[derive(Debug)]
pub struct Outcome {
    pub worked: bool,
    pub text: String,
}

/// A call that an app is still making.
pub struct Running {
    kind: Kind,
    call: Child,
}

impl App {
    /// An app that has just been given this URL.
    pub fn new(kind: Kind, url: &str) -> Self {
        let app = Self {
            kind,
            // The browser is how apps start one. What they open ends up in /tmp/opened.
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
            // Its own `codex mcp add` signs in at once, and some tests need it before that.
            Kind::Codex => {
                let settings = format!("[mcp_servers.proxy]\nurl = \"{url}\"");
                let write = r#"mkdir -p ~/.codex && echo "$1" > ~/.codex/config.toml"#;
                app.run(&["sh", "-c", write, "sh", &settings])
            }
        };
        app
    }

    /// An app that this person has approved.
    pub async fn signed_in(kind: Kind, url: &str, person: &mut Browser) -> Self {
        let app = Self::new(kind, url);
        app.sign_in(person).await;
        app
    }

    /// An app that this person has approved under this name.
    pub async fn signed_in_as(name: &str, kind: Kind, url: &str, person: &mut Browser) -> Self {
        let app = Self::new(kind, url);
        app.approve(person, Some(name)).await;
        app
    }

    /// Starts to sign in, and returns the address that it opens in the browser.
    pub async fn opens(&self) -> String {
        // It runs on until its computer goes away.
        drop(self.start_sign_in());
        self.opened().await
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

    async fn opened(&self) -> String {
        let page = wait_for("The sign-in page", async || self.read("/tmp/opened")).await;
        page.trim().to_owned()
    }

    /// The app opens the browser, and the person approves it there.
    pub async fn sign_in(&self, person: &mut Browser) {
        self.approve(person, None).await;
    }

    /// Without a name, the person leaves the one that the page suggests.
    async fn approve(&self, person: &mut Browser, name: Option<&str>) {
        let mut waiting = self.start_sign_in();
        person.go(&self.opened().await);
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
        self.run(&["rm", "/tmp/opened"]);
    }

    /// How it calls itself on the approval page.
    pub fn name(&self) -> &'static str {
        match self.kind {
            Kind::ClaudeCode => "Claude Code",
            Kind::Codex => "Codex",
        }
    }

    /// Whether it has opened the browser since it signed in.
    pub fn wants_to_sign_in(&self) -> bool {
        self.read("/tmp/opened").is_some()
    }

    pub fn call(&self, call: &Call) -> Outcome {
        self.begin(call).outcome()
    }

    /// Starts a call that may need an answer first.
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

    /// Makes a call, then stays open and connected. Only Codex can do that without a model.
    pub async fn call_and_stay(&self, call: &Call) {
        let line = format!(
            "node codex.ts '{}' '{}' stay > /tmp/stays",
            call.name(),
            call.text
        );
        docker(&["exec", "--detach", &self.computer.0, "sh", "-c", &line]);
        let result = wait_for("The call", async || self.read("/tmp/stays")).await;
        assert!(codex_result(&result).worked, "{result}");
    }

    /// Every approval prompt that the app has shown.
    pub fn prompts(&self) -> Vec<String> {
        let prompts = self.read("/tmp/prompts").unwrap_or_default();
        prompts
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// Waits for the first prompt.
    pub async fn prompt(&self) -> String {
        wait_for("The prompt", async || self.prompts().pop()).await
    }

    /// Answers the open prompt with "accept" or "decline".
    pub fn answer(&self, answer: &str) {
        // Moved into place, so nobody reads half of it.
        let line = format!("printf {answer} > /tmp/half && mv /tmp/half /tmp/answer");
        self.run(&["sh", "-c", &line]);
    }

    /// Closes the app while it shows a prompt.
    pub fn leave(&self, mut call: Running) {
        match self.kind {
            Kind::ClaudeCode => drop(docker(&["kill", &self.computer.0])),
            Kind::Codex => self.answer("leave"),
        }
        call.call.wait().unwrap();
    }

    /// The access that Claude Code got from signing in.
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

    /// What's in a file on its computer, if there is anything.
    fn read(&self, file: &str) -> Option<String> {
        let done = self.command(&["cat", file]).output().unwrap();
        let text = String::from_utf8(done.stdout).unwrap();
        (!text.trim().is_empty()).then_some(text)
    }
}

impl Running {
    /// Whether the app is still waiting for its answer.
    pub fn waits(&mut self) -> bool {
        thread::sleep(Duration::from_secs(1));
        self.call.try_wait().unwrap().is_none()
    }

    pub fn outcome(self) -> Outcome {
        let done = self.call.wait_with_output().unwrap();
        let output = String::from_utf8(done.stdout).unwrap();
        let outcome = match self.kind {
            Kind::Codex => codex_result(&output),
            Kind::ClaudeCode => {
                let (worked, text) = tool_results(&output).pop().unwrap_or_default();
                Outcome { worked, text }
            }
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

/// Of each tool call that Claude Code reports: whether it went well, and what came back.
pub fn tool_results(output: &str) -> Vec<(bool, String)> {
    let messages = output
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok());
    messages
        .filter_map(|message| message["message"]["content"].as_array().cloned())
        .flatten()
        .filter(|part| part["type"] == "tool_result")
        .map(|part| (part["is_error"] != true, part["content"].to_string()))
        .collect()
}
