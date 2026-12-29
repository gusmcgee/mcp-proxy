//! A person at the dashboard, in a real browser. `test-servers/browser.mts` does what this says.

use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{ChildStdin, ChildStdout},
};

/// A made-up password, set on the first visit.
pub const PASSWORD: &str = "made-up-password-7";

/// One person's browser. Another one shares nothing with it.
pub struct Browser {
    program: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    dashboard: String,
}

impl Browser {
    /// Opens the dashboard.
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

    /// Opens the dashboard for the first time and sets the password.
    pub fn first_visit(proxy: &Proxy) -> Self {
        let mut browser = Self::open(proxy);
        browser.fill("One-time code", &proxy.code());
        browser.fill("New password", PASSWORD);
        browser.press("Set password");
        browser.see("Add server");
        browser
    }

    fn tell(&mut self, instruction: Value) -> Value {
        writeln!(self.input, "{instruction}").unwrap();
        let mut answer = String::new();
        self.output.read_line(&mut answer).unwrap();
        let mut answer: Value = serde_json::from_str(&answer).expect("the browser has stopped");
        if let Some(problem) = answer["failed"].as_str() {
            panic!("{instruction}: {problem}");
        }
        answer["done"].take()
    }

    /// Opens a page of the dashboard, or any address.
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

    /// Waits until the page shows this.
    pub fn see(&mut self, text: &str) {
        self.tell(json!({ "do": "see", "value": text }));
    }

    /// Everything the page shows now.
    pub fn text(&mut self) -> String {
        let text = self.tell(json!({ "do": "text" }));
        text.as_str().unwrap().to_owned()
    }

    /// The page's error, once it shows one.
    pub fn error(&mut self) -> String {
        let error = self.tell(json!({ "do": "error" }));
        error.as_str().unwrap().to_owned()
    }

    /// Makes a profile and returns its URL.
    pub fn make_profile(&mut self, name: &str) -> String {
        self.fill("Profile name", name);
        self.press("Make profile");
        self.tell(json!({ "do": "see", "section": name, "value": "/p/" }));
        let text = self.profile(name);
        let url = text.split_whitespace().find(|word| word.contains("/p/"));
        url.unwrap().to_owned()
    }

    /// Fills in the form for a new server and sends it.
    pub fn add_server(&mut self, url: &str, name: &str, profile: &str) {
        self.fill("Server URL", url);
        self.fill("Name", name);
        self.tell(json!({ "do": "choose", "name": "Profile", "value": profile }));
        self.press("Add server");
    }

    /// Waits until the profile shows this, such as an app or a server.
    pub fn see_in(&mut self, profile: &str, text: &str) {
        self.tell(json!({ "do": "see", "section": profile, "value": text }));
    }

    /// Everything that the profile's part of the page shows.
    pub fn profile(&mut self, name: &str) -> String {
        let text = self.tell(json!({ "do": "text", "section": name }));
        text.as_str().unwrap().to_owned()
    }

    /// Names the app that asks for access, on the approval page.
    pub fn name_app(&mut self, name: &str) {
        self.fill("Name", name);
    }

    /// Removes an app from a profile, and waits until it's gone.
    pub fn remove_app(&mut self, profile: &str, app: &str) {
        self.tell(json!({ "do": "press", "section": profile, "item": app, "name": "Remove" }));
        self.tell(json!({ "do": "gone", "section": profile, "value": app }));
    }

    /// Waits until the browser has gone back to the app that opened the dashboard.
    pub fn back_at_the_app(&mut self) {
        let dashboard = self.dashboard.clone();
        self.tell(json!({ "do": "left", "value": dashboard }));
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        // The container ends when its input does, but not if the browser hangs.
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}
