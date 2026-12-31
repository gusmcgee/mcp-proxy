use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{ChildStdin, ChildStdout},
};

pub const PASSWORD: &str = "made-up-password-7";

pub struct Browser {
    program: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    dashboard: String,
}

impl Browser {
    pub fn open(proxy: &Proxy) -> Self {
        let mut program = Command::new("docker")
            .args(["run", "--rm", "--interactive", "--init", "--network=host"])
            .arg(&*BROWSER)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut browser = Self {
            input: program.stdin.take().unwrap(),
            output: BufReader::new(program.stdout.take().unwrap()),
            program,
            dashboard: proxy.dashboard(),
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

    pub fn back_at_the_app(&mut self) {
        let dashboard = self.dashboard.clone();
        self.tell(json!({ "do": "left", "value": dashboard }));
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}
