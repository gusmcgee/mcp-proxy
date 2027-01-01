use crate::common;

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
};
use backend::upstream;
use common::*;
use serde_json::{Value, json};
use std::{
    mem::discriminant,
    sync::{Arc, Mutex},
};
use tokio::net::TcpListener;

const SESSION: &str = "made-up-session";
const EVENTS: [(&str, &str); 1] = [("content-type", "text/event-stream")];
const LAST_PAGE: &str = "the rest";

#[derive(Clone, Default)]
struct TaskServer {
    lists: Arc<Mutex<Vec<(Value, Value)>>>,
}

impl TaskServer {
    async fn start(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let router = Router::new()
            .route("/{how}", post(Self::answer).get(Self::resume))
            .with_state(self.clone());
        tokio::spawn(async { axum::serve(listener, router).await });
        format!("http://{address}")
    }

    fn lists(&self) -> usize {
        self.lists.lock().unwrap().len()
    }

    async fn answer(
        State(server): State<Self>,
        Path(how): Path<String>,
        headers: HeaderMap,
        Json(message): Json<Value>,
    ) -> Response {
        if headers["authorization"] != format!("Bearer {}", key_of("work")) {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        match message["method"].as_str().unwrap() {
            "server/discover" => {
                let error = json!({ "code": -32601, "message": "Method not found" });
                Json(json!({ "jsonrpc": "2.0", "id": message["id"], "error": error }))
                    .into_response()
            }
            "initialize" => {
                let mut capabilities = json!({ "tools": {} });
                if how != "no_tasks" {
                    capabilities["tasks"] = json!({ "requests": { "tools": { "call": {} } } });
                }
                let result = json!({
                    "protocolVersion": "2025-11-25",
                    "capabilities": capabilities,
                    "serverInfo": { "name": "tasks", "version": "1.0.0" },
                });
                let session = [("mcp-session-id", SESSION)];
                (session, Json(answer_to(&message["id"], &result))).into_response()
            }
            "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
            "tools/list" => server.list(&how, &headers, &message),
            other => panic!("nobody taught it to answer {other}"),
        }
    }

    fn list(&self, how: &str, headers: &HeaderMap, message: &Value) -> Response {
        assert_eq!(headers["mcp-session-id"], SESSION);
        assert_eq!(headers["mcp-protocol-version"], "2025-11-25");
        let id = message["id"].clone();
        let cursor = message["params"]["cursor"].clone();
        let asked_before = {
            let mut lists = self.lists.lock().unwrap();
            let repeats_an_id = lists.iter().any(|(before, _)| *before == id);
            assert!(!repeats_an_id, "a session uses each ID once: {message}");
            let asked_before = lists.iter().any(|(_, before)| *before == cursor);
            lists.push((id.clone(), cursor.clone()));
            asked_before
        };
        let answer = answer_to(&id, &page(&cursor));
        match how {
            "events" => (EVENTS, format!("data: {answer}\n\n")).into_response(),
            "resumed_events" => {
                let id = json!([id, cursor]);
                (EVENTS, format!("id: {id}\nretry: 1\ndata: \n\n")).into_response()
            }
            "down_later" if asked_before => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            "too_large_later" if asked_before => {
                let text = " ".repeat(upstream::MAX_MESSAGE) + &answer.to_string();
                ([("content-type", "application/json")], text).into_response()
            }
            _ => Json(answer).into_response(),
        }
    }

    async fn resume(headers: HeaderMap) -> Response {
        let Some(id) = headers.get("last-event-id") else {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        };
        let [id, cursor]: [Value; 2] = serde_json::from_slice(id.as_bytes()).unwrap();
        let answer = answer_to(&id, &page(&cursor));
        (EVENTS, format!("data: {answer}\n\n")).into_response()
    }
}

fn answer_to(id: &Value, result: &Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn page(cursor: &Value) -> Value {
    let tool = |name: &str, execution: Value| {
        let mut tool = json!({ "name": name, "inputSchema": { "type": "object" } });
        if !execution.is_null() {
            tool["execution"] = execution;
        }
        tool
    };
    if cursor == LAST_PAGE {
        let only_as_task = tool("import", json!({ "taskSupport": "required" }));
        return json!({ "tools": [only_as_task, tool("search", json!(null))] });
    }
    json!({
        "tools": [
            tool("send", json!({})),
            tool("export", json!({ "taskSupport": "required" })),
            tool("either_way", json!({ "taskSupport": "optional" })),
            tool("never_as_task", json!({ "taskSupport": "forbidden" })),
        ],
        "nextCursor": LAST_PAGE,
    })
}

async fn names(url: &str) -> Result<Vec<String>, upstream::Failure> {
    let client = upstream::client().unwrap();
    let key = key_of("work").into();
    let tools = upstream::tools(&client, url, Some(&key)).await?;
    Ok(tools.iter().map(|tool| tool.name.to_string()).collect())
}

#[tokio::test]
async fn tools_that_only_run_as_tasks_are_hidden() {
    for how in ["json", "events", "resumed_events"] {
        let url = TaskServer::default().start().await;
        let names = names(&format!("{url}/{how}")).await;
        let names = names.unwrap_or_else(|_| panic!("{how} can't be used"));
        assert_eq!(
            names,
            ["send", "either_way", "never_as_task", "search"],
            "{how}"
        );
    }
}

#[tokio::test]
async fn the_mark_means_nothing_on_a_server_without_tasks() {
    let server = TaskServer::default();
    let url = server.start().await;
    let names = names(&format!("{url}/no_tasks")).await;
    let names = names.unwrap_or_else(|_| panic!("it can't be used"));
    let all = [
        "send",
        "export",
        "either_way",
        "never_as_task",
        "import",
        "search",
    ];
    assert_eq!(names, all);
    let pages = 2;
    assert_eq!(server.lists(), pages);
}

#[tokio::test]
async fn a_list_whose_marks_cant_be_read_isnt_used() {
    use upstream::Failure::{Unreachable, Unusable};
    for (how, expected) in [("down_later", Unreachable), ("too_large_later", Unusable)] {
        let url = TaskServer::default().start().await;
        let Err(failure) = names(&format!("{url}/{how}")).await else {
            panic!("{how} can be used");
        };
        assert_eq!(discriminant(&failure), discriminant(&expected), "{how}");
    }
}
