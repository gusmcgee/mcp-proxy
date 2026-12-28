//! A small app that speaks the version from before 2026-07-28, as Codex does. It can misbehave, and there can be many.

use super::{Call, Proxy, TestServer, key_of};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use std::sync::{
    LazyLock,
    atomic::{AtomicU64, Ordering},
};

static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .pool_max_idle_per_host(0)
        .build()
        .unwrap()
});

/// An app with a session of its own.
pub struct OldApp {
    pub url: String,
    pub key: String,
    pub session: String,
    last_id: AtomicU64,
}

/// A call that the app has made, with the stream on which the proxy answers it.
pub struct Running {
    /// The call's number.
    pub id: u64,
    response: Response,
    /// What came and isn't read yet.
    unread: Vec<u8>,
}

impl TestServer {
    /// One with these accounts and all its tools that ask first.
    pub async fn asking(accounts: &[&str]) -> Self {
        let accounts = accounts
            .iter()
            .map(|account| (key_of(account), json!(account)))
            .collect();
        Self::start_at("127.0.0.1", accounts, "ASKS=1").await
    }
}

impl OldApp {
    /// Opens a session, as an app that can show questions.
    pub async fn open(proxy: &Proxy, key: &str) -> Self {
        Self::open_with(proxy, key, json!({ "elicitation": {} })).await
    }

    /// Opens a session, as an app that can do this.
    pub async fn open_with(proxy: &Proxy, key: &str, capabilities: Value) -> Self {
        let mut app = Self {
            url: proxy.url(),
            key: key.into(),
            session: String::new(),
            last_id: AtomicU64::new(0),
        };
        let parameters = json!({
            "protocolVersion": "2025-11-25",
            "capabilities": capabilities,
            "clientInfo": { "name": "old", "version": "1.0.0" },
        });
        let mut started = app.start("initialize", parameters).await;
        app.session = started.response.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .into();
        let answer = started.next().await.unwrap();
        assert_eq!(answer["result"]["protocolVersion"], "2025-11-25");
        let status = app
            .post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await
            .status();
        assert_eq!(status, StatusCode::ACCEPTED);
        app
    }

    /// Sends a request with the app's key and session.
    pub async fn send(&self, method: Method, body: Option<&Value>) -> Response {
        let mut request = CLIENT
            .request(method, &self.url)
            .header("authorization", format!("Bearer {}", self.key))
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-11-25");
        if !self.session.is_empty() {
            request = request.header("mcp-session-id", &self.session);
        }
        if let Some(body) = body {
            request = request.json(body);
        }
        request.send().await.expect("the proxy didn't answer")
    }

    async fn post(&self, message: &Value) -> Response {
        self.send(Method::POST, Some(message)).await
    }

    async fn start(&self, method: &str, parameters: Value) -> Running {
        let id = self.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": parameters });
        let response = self.post(&message).await;
        assert_eq!(response.status(), StatusCode::OK, "{method}");
        Running {
            id,
            response,
            unread: Vec::new(),
        }
    }

    /// Makes a call and doesn't wait for anything.
    pub async fn begin(&self, call: &Call) -> Running {
        let parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
        self.start("tools/call", parameters).await
    }

    /// Makes a call that nobody is asked about.
    pub async fn call(&self, call: &Call) -> Value {
        self.begin(call).await.next().await.unwrap()
    }

    /// Answers a question with `accept`, `decline` or `cancel`.
    pub async fn answer(&self, question: &Value, action: &str) -> StatusCode {
        let result = answer(action);
        let message = json!({ "jsonrpc": "2.0", "id": question["id"], "result": result });
        self.post(&message).await.status()
    }

    /// Says that it doesn't want the call's result anymore.
    pub async fn cancel(&self, call: &Running) {
        let parameters = json!({ "requestId": call.id });
        let message =
            json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": parameters });
        assert_eq!(self.post(&message).await.status(), StatusCode::ACCEPTED);
    }

    /// Ends its session.
    pub async fn leave(&self) -> StatusCode {
        self.send(Method::DELETE, None).await.status()
    }
}

/// What an app sends when the person answers like this.
pub fn answer(action: &str) -> Value {
    match action {
        "accept" => json!({ "action": action, "content": { "sure": true } }),
        _ => json!({ "action": action }),
    }
}

impl Running {
    /// The next message on the call's stream, or nothing once that has ended.
    pub async fn next(&mut self) -> Option<Value> {
        loop {
            while let Some(end) = self.unread.iter().position(|byte| *byte == b'\n') {
                let line: Vec<_> = self.unread.drain(..=end).collect();
                let data = line.strip_prefix(b"data:");
                if let Some(message) = data.and_then(|data| serde_json::from_slice(data).ok()) {
                    return Some(message);
                }
            }
            self.unread.extend(self.response.chunk().await.ok()??);
        }
    }

    /// The question that the call waits for.
    pub async fn question(&mut self) -> Value {
        let question = self.next().await.expect("the stream ended");
        assert_eq!(question["method"], "elicitation/create", "{question}");
        question
    }
}
