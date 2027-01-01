use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{ChildStdin, ChildStdout},
};

pub const PASSWORD: &str = "made-up-password-7";

// Chromium gives up requests when a network of the computer changes, unless it can't see that.
const HIDES_NETWORK_CHANGES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../test-servers/hides-network-changes.json"
);

pub type PageError = String;

pub struct Browser {
    program: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    dashboard: String,
}

impl Browser {
    pub fn open(proxy: &Proxy) -> Self {
        Self::open_at(proxy.dashboard())
    }

    pub fn open_at(address: String) -> Self {
        let mut program = Command::new("docker")
            .args(["run", "--rm", "--interactive", "--init", "--network=host"])
            .arg(format!("--security-opt=seccomp={HIDES_NETWORK_CHANGES}"))
            .arg(&*BROWSER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut browser = Self {
            input: program.stdin.take().unwrap(),
            output: BufReader::new(program.stdout.take().unwrap()),
            program,
            dashboard: address,
        };
        browser.go("/");
        browser
    }

    pub fn first_visit(proxy: &Proxy) -> Self {
        let mut browser = Self::open(proxy);
        browser.fill("One-time code", &proxy.code());
        browser.fill("New password", PASSWORD);
        browser.press("Set password");
        browser.see("Add server");
        browser
    }

    pub fn signed_in(proxy: &Proxy) -> Self {
        let mut browser = Self::open(proxy);
        browser.fill("Password", PASSWORD);
        browser.press("Sign in");
        browser.see("Sign out");
        browser
    }

    pub(super) fn dashboard(&self) -> String {
        self.dashboard.clone()
    }

    pub(super) fn tell(&mut self, instruction: Value) -> Value {
        writeln!(self.input, "{instruction}").unwrap();
        let mut answer = String::new();
        self.output.read_line(&mut answer).unwrap();
        let mut answer: Value = serde_json::from_str(&answer).expect("the browser has stopped");
        if let Some(problem) = answer["failed"].as_str() {
            panic!("{instruction}: {problem}");
        }
        answer["done"].take()
    }

    pub fn go(&mut self, to: &str) {
        let address = if to.starts_with('/') {
            format!("{}{to}", self.dashboard)
        } else {
            to.to_owned()
        };
        self.tell(json!({ "do": "open", "value": address }));
    }

    pub fn fill(&mut self, field: &str, text: &str) {
        self.tell(json!({ "do": "fill", "name": field, "value": text }));
    }

    pub fn press(&mut self, button: &str) {
        self.tell(json!({ "do": "press", "name": button }));
    }

    pub fn see(&mut self, text: &str) {
        self.tell(json!({ "do": "see", "value": text }));
    }

    pub fn text(&mut self) -> String {
        let text = self.tell(json!({ "do": "text" }));
        text.as_str().unwrap().to_owned()
    }

    pub fn error(&mut self) -> String {
        let error = self.tell(json!({ "do": "error" }));
        error.as_str().unwrap().to_owned()
    }

    pub fn leave_by(&mut self, button: &str) -> Option<PageError> {
        let error = self.tell(json!({ "do": "leave", "name": button }));
        error.as_str().map(str::to_owned)
    }

    pub fn ask_for(&mut self, seconds: u32) {
        self.tell(json!({ "do": "ask", "value": seconds.to_string() }));
    }

    pub fn failed_requests(&mut self) -> Value {
        self.tell(json!({ "do": "failed" }))
    }

    pub fn received(&mut self) -> String {
        let received = self.tell(json!({ "do": "received" }));
        received.as_str().unwrap().to_owned()
    }

    pub fn name_app(&mut self, name: &str) {
        self.fill("Name", name);
    }

    pub fn back_at_the_app(&mut self) {
        let dashboard = self.dashboard();
        self.tell(json!({ "do": "left", "value": dashboard }));
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}
