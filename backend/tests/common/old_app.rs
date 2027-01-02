use super::{CLIENT_FOR_CALLS_AT_ONCE, Call, Proxy, TestServer, key_of};
use reqwest::{Method, RequestBuilder, Response, StatusCode, header::HeaderValue};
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
    pub id: Value,
    response: Response,
    unread: Vec<u8>,
    last_event: Option<HeaderValue>,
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
        let sent = self.request(method, body).send().await;
        sent.expect("the proxy didn't answer")
    }

    fn request(&self, method: Method, body: Option<&Value>) -> RequestBuilder {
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
        request
    }

    pub async fn ask_for_the_rest(&self, call: &mut Running) {
        while call.last_event.is_none() {
            call.next_event().await.expect("no event had a number");
        }
        let last_event = call.last_event.as_ref().unwrap();
        let request = self.request(Method::GET, None);
        let rest = request.header("last-event-id", last_event).send().await;
        call.response = rest.expect("the proxy didn't answer");
        call.unread.clear();
        assert_eq!(call.response.status(), StatusCode::OK);
    }

    async fn post(&self, message: &Value) -> Response {
        self.send(Method::POST, Some(message)).await
    }

    async fn start(&self, method: &str, parameters: Value) -> Running {
        let id = self.last_id.fetch_add(1, Ordering::Relaxed) + 1;
        self.start_as(json!(id), method, parameters).await
    }

    async fn start_as(&self, id: Value, method: &str, parameters: Value) -> Running {
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": parameters });
        let response = self.post(&message).await;
        assert_eq!(response.status(), StatusCode::OK, "{method}");
        Running {
            id,
            response,
            unread: Vec::new(),
            last_event: None,
        }
    }

    pub async fn begin(&self, call: &Call) -> Running {
        let parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
        self.start("tools/call", parameters).await
    }

    pub async fn begin_as(&self, id: Value, call: &Call) -> Running {
        let parameters = json!({ "name": call.name(), "arguments": { "text": call.text } });
        self.start_as(id, "tools/call", parameters).await
    }

    pub async fn begin_with_progress(&self, call: &Call) -> Running {
        let parameters = json!({
            "name": call.name(),
            "arguments": { "text": call.text },
            "_meta": { "progressToken": call.text },
        });
        self.start("tools/call", parameters).await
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

pub fn answer(action: &str) -> Value {
    match action {
        "accept" => json!({ "action": action, "content": { "sure": true } }),
        _ => json!({ "action": action }),
    }
}

impl Running {
    pub async fn next(&mut self) -> Option<Value> {
        loop {
            if let Some(message) = self.next_event().await? {
                return Some(message);
            }
        }
    }

    async fn next_event(&mut self) -> Option<Option<Value>> {
        let length = loop {
            if let Some(end) = self.unread.windows(2).position(|bytes| bytes == b"\n\n") {
                break end + 2;
            }
            self.unread.extend(self.response.chunk().await.ok()??);
        };
        let event: Vec<_> = self.unread.drain(..length).collect();
        let mut message = None;
        for line in event.split(|byte| *byte == b'\n') {
            if let Some(number) = line.strip_prefix(b"id:") {
                let number = HeaderValue::from_bytes(number.trim_ascii());
                self.last_event = Some(number.expect("no header can hold the number"));
            } else if let Some(data) = line.strip_prefix(b"data:") {
                message = serde_json::from_slice(data).ok();
            }
        }
        Some(message)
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
