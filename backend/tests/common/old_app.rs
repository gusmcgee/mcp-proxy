use super::{CLIENT_FOR_CALLS_AT_ONCE, Call, Proxy, TestServer, key_of};
use reqwest::{Method, Response, StatusCode};
use serde_json::{Value, json};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::time::timeout;

const LONGEST_WAIT: Duration = Duration::from_secs(15);

pub struct OldApp {
    pub url: String,
    pub key: String,
    pub session: String,
    pub started: Value,
    last_id: AtomicU64,
}

pub struct Running {
    pub id: u64,
    response: Response,
    unread: Vec<u8>,
}

impl TestServer {
    pub async fn asking(accounts: &[&str]) -> Self {
        let accounts = accounts
            .iter()
            .map(|account| (key_of(account), json!(account)))
            .collect();
        Self::start_at("127.0.0.1", accounts, json!({ "asks": true })).await
    }
}

impl OldApp {
    pub async fn open(proxy: &Proxy, key: &str) -> Self {
        Self::open_with(proxy, key, json!({ "elicitation": {} })).await
    }

    pub async fn open_with(proxy: &Proxy, key: &str, capabilities: Value) -> Self {
        Self::open_at_with(&proxy.url(), key, capabilities).await
    }

    pub async fn open_at(url: &str, key: &str) -> Self {
        Self::open_at_with(url, key, json!({})).await
    }

    pub async fn with_forms_at(url: &str, key: &str) -> Self {
        Self::open_at_with(url, key, json!({ "elicitation": {} })).await
    }

    async fn open_at_with(url: &str, key: &str, capabilities: Value) -> Self {
        let mut app = Self {
            url: url.into(),
            key: key.into(),
            session: String::new(),
            started: Value::Null,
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
        app.started = started.next().await.unwrap();
        assert_eq!(app.started["result"]["protocolVersion"], "2025-11-25");
        let status = app
            .post(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await
            .status();
        assert_eq!(status, StatusCode::ACCEPTED);
        app
    }

    pub async fn send(&self, method: Method, body: Option<&Value>) -> Response {
        let sent = self.try_send(method, body).await;
        sent.expect("the proxy didn't answer")
    }

    async fn try_send(&self, method: Method, body: Option<&Value>) -> reqwest::Result<Response> {
        let mut request = CLIENT_FOR_CALLS_AT_ONCE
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
        request.send().await
    }

    async fn post(&self, message: &Value) -> Response {
        self.send(Method::POST, Some(message)).await
    }

    async fn start(&self, method: &str, parameters: Value) -> Running {
        let id = self.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": parameters });
        let response = self.post(&message).await;
        assert_eq!(response.status(), StatusCode::OK, "{method}");
        Running::reading(id, response)
    }

    pub async fn begin(&self, call: &Call) -> Running {
        let parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
        self.start("tools/call", parameters).await
    }

    pub async fn begin_with_progress(&self, call: &Call) -> Running {
        self.start("tools/call", with_progress(call)).await
    }

    pub async fn try_begin_with_progress(&self, call: &Call) -> Option<Running> {
        let id = self.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        let parameters = with_progress(call);
        let message =
            json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": parameters });
        let sent = self.try_send(Method::POST, Some(&message)).await;
        Some(Running::reading(id, sent.ok()?))
    }

    pub async fn try_answer(&self, question: &Value, action: &str) -> Option<StatusCode> {
        let result = answer(action);
        let message = json!({ "jsonrpc": "2.0", "id": question["id"], "result": result });
        let sent = self.try_send(Method::POST, Some(&message)).await;
        Some(sent.ok()?.status())
    }

    pub async fn try_cancel(&self, call: &Running) -> Option<StatusCode> {
        let parameters = json!({ "requestId": call.id });
        let message =
            json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": parameters });
        let sent = self.try_send(Method::POST, Some(&message)).await;
        Some(sent.ok()?.status())
    }

    pub async fn tools(&self) -> Vec<String> {
        let mut asked = self.start("tools/list", json!({})).await;
        let answer = asked.next().await.unwrap();
        let tools = answer["result"]["tools"].as_array();
        let mut names: Vec<_> = tools
            .unwrap_or_else(|| panic!("no tools: {answer}"))
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    pub async fn try_call(&self, call: &Call) -> (bool, String) {
        let answer = self.call(call).await;
        let result = &answer["result"];
        let worked = result["content"].is_array() && result["isError"] != true;
        (worked, answer.to_string())
    }

    pub async fn call(&self, call: &Call) -> Value {
        self.begin(call).await.next().await.unwrap()
    }

    pub async fn answer(&self, question: &Value, action: &str) -> StatusCode {
        let result = answer(action);
        let message = json!({ "jsonrpc": "2.0", "id": question["id"], "result": result });
        self.post(&message).await.status()
    }

    pub async fn answer_with_an_error(&self, question: &Value) -> StatusCode {
        let error = json!({ "code": -32603, "message": "Nobody is there" });
        let message = json!({ "jsonrpc": "2.0", "id": question["id"], "error": error });
        self.post(&message).await.status()
    }

    pub async fn cancel(&self, call: &Running) {
        let parameters = json!({ "requestId": call.id });
        let message =
            json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": parameters });
        assert_eq!(self.post(&message).await.status(), StatusCode::ACCEPTED);
    }

    pub async fn leave(&self) -> StatusCode {
        self.send(Method::DELETE, None).await.status()
    }
}

pub fn with_progress(call: &Call) -> Value {
    json!({
        "name": call.name(),
        "arguments": { "text": call.text },
        "_meta": { "progressToken": call.text },
    })
}

pub fn answer(action: &str) -> Value {
    match action {
        "accept" => json!({ "action": action, "content": { "sure": true } }),
        _ => json!({ "action": action }),
    }
}

impl Running {
    pub fn reading(id: u64, response: Response) -> Self {
        Self {
            id,
            response,
            unread: Vec::new(),
        }
    }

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

    pub async fn hear(&mut self) -> Value {
        let heard = timeout(LONGEST_WAIT, self.next()).await;
        let heard = heard.expect("nothing came in 15 seconds");
        heard.expect("the stream ended")
    }

    pub async fn end(&mut self) -> Value {
        loop {
            let message = self.hear().await;
            if message["id"] == self.id && message["method"].is_null() {
                return message;
            }
        }
    }

    pub async fn question(&mut self) -> Value {
        let question = self.hear().await;
        assert_eq!(question["method"], "elicitation/create", "{question}");
        question
    }
}
