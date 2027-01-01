use super::Connection;
use axum::http::{HeaderName, HeaderValue, header::ACCEPT};
use futures_util::{StreamExt, TryStreamExt};
use rmcp::{
    model::{
        ClientJsonRpcMessage, ClientRequest, JsonObject, RequestId, ServerJsonRpcMessage,
        ServerResult,
    },
    transport::{
        common::{
            client_side_sse::BoxedSseResponse,
            http_header::{EVENT_STREAM_MIME_TYPE, HEADER_SESSION_ID, JSON_MIME_TYPE},
        },
        streamable_http_client::{
            StreamableHttpClient, StreamableHttpError, StreamableHttpPostResponse,
            StreamableHttpResponseLimits,
        },
    },
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

type Headers = HashMap<HeaderName, HeaderValue>;
type Result<T> = std::result::Result<T, StreamableHttpError<reqwest::Error>>;

// rmcp 3.17.1 drops a tool's `execution`, so the mark has to be read before rmcp reads the list.
#[derive(Clone)]
pub struct HidesTaskOnlyTools {
    client: reqwest::Client,
    server_runs_tools_as_tasks: Arc<AtomicBool>,
}

impl HidesTaskOnlyTools {
    pub fn new(client: &reqwest::Client) -> Self {
        Self {
            client: client.clone(),
            server_runs_tools_as_tasks: Arc::default(),
        }
    }

    pub fn learn_if_the_server_has_tasks(&self, connection: &Connection) {
        let has_tasks = connection.peer_info().is_some_and(|server| {
            let tasks = server.capabilities.extra.get("tasks");
            tasks.is_some_and(|tasks| tasks.pointer("/requests/tools/call").is_some())
        });
        self.server_runs_tools_as_tasks.store(has_tasks, Relaxed);
    }

    fn hide_in(&self, events: BoxedSseResponse) -> BoxedSseResponse {
        let has_tasks = Arc::clone(&self.server_runs_tools_as_tasks);
        events
            .map_ok(move |mut event| {
                if has_tasks.load(Relaxed) {
                    event.data = event.data.map(hide_in_text);
                }
                event
            })
            .boxed()
    }

    async fn answer_with_marks(
        &self,
        uri: &str,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        key: Option<String>,
        headers: Headers,
        max_size: usize,
    ) -> Result<JsonObject> {
        let accepted = [EVENT_STREAM_MIME_TYPE, JSON_MIME_TYPE].join(", ");
        let mut asked = self.client.post(uri).header(ACCEPT, accepted);
        if let Some(key) = key {
            asked = asked.bearer_auth(key);
        }
        if let Some(session) = session {
            asked = asked.header(HEADER_SESSION_ID, &*session);
        }
        let asked = asked.headers(headers.into_iter().collect()).json(&message);
        let answer = asked.send().await.and_then(|it| it.error_for_status());
        let mut answer = answer.map_err(StreamableHttpError::Client)?;
        let mut text = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(StreamableHttpError::Client)? {
            if part.len() > max_size - text.len() {
                return Err(StreamableHttpError::ResponseBodyTooLarge { max_size });
            }
            text.extend_from_slice(&part);
        }

        Ok(serde_json::from_slice(&text)?)
    }
}

fn hide_in_text(text: String) -> String {
    let Ok(mut message) = serde_json::from_str(&text) else {
        return text;
    };
    hide(&mut message);
    message.to_string()
}

fn hide(message: &mut Value) {
    let tools = message.pointer_mut("/result/tools");
    if let Some(tools) = tools.and_then(Value::as_array_mut) {
        let required = json!("required");
        tools.retain(|tool| tool.pointer("/execution/taskSupport") != Some(&required));
    }
}

impl StreamableHttpClient for HidesTaskOnlyTools {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        key: Option<String>,
        headers: Headers,
    ) -> Result<StreamableHttpPostResponse> {
        let limits = StreamableHttpResponseLimits::default();
        self.post_message_with_response_limits(uri, message, session, key, headers, limits)
            .await
    }

    async fn post_message_with_response_limits(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        key: Option<String>,
        headers: Headers,
        limits: StreamableHttpResponseLimits,
    ) -> Result<StreamableHttpPostResponse> {
        let post = |message| {
            self.client.post_message_with_response_limits(
                uri.clone(),
                message,
                session.clone(),
                key.clone(),
                headers.clone(),
                limits,
            )
        };
        let lists_tools = matches!(
            &message,
            ClientJsonRpcMessage::Request(request)
                if matches!(request.request, ClientRequest::ListToolsRequest(_))
        );
        if !lists_tools || !self.server_runs_tools_as_tasks.load(Relaxed) {
            return post(message).await;
        }
        match post(message.clone()).await? {
            StreamableHttpPostResponse::Sse(events, session) => Ok(
                StreamableHttpPostResponse::Sse(self.hide_in(events), session),
            ),
            StreamableHttpPostResponse::Json(ServerJsonRpcMessage::Response(list), new_session)
                if matches!(&list.result, ServerResult::ListToolsResult(list) if !list.tools.is_empty()) =>
            {
                let mut again = message;
                if let ClientJsonRpcMessage::Request(request) = &mut again {
                    request.id = RequestId::String(format!("{} again", list.id).into());
                }
                let max_size = limits.max_json_response_size;
                let mut answer = self
                    .answer_with_marks(&uri, again, session, key, headers, max_size)
                    .await?;
                answer.insert("id".into(), json!(list.id));
                let mut answer = Value::Object(answer);
                hide(&mut answer);
                let list = serde_json::from_value(answer)?;
                Ok(StreamableHttpPostResponse::Json(list, new_session))
            }
            other => Ok(other),
        }
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session: Arc<str>,
        key: Option<String>,
        headers: Headers,
    ) -> Result<()> {
        self.client.delete_session(uri, session, key, headers).await
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session: Option<Arc<str>>,
        last_event: Option<String>,
        key: Option<String>,
        headers: Headers,
    ) -> Result<BoxedSseResponse> {
        let events = self
            .client
            .get_stream(uri, session, last_event, key, headers)
            .await?;
        Ok(self.hide_in(events))
    }

    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session: Option<Arc<str>>,
        last_event: Option<String>,
        key: Option<String>,
        headers: Headers,
        max_size: usize,
    ) -> Result<BoxedSseResponse> {
        let events = self
            .client
            .get_stream_with_max_sse_event_size(uri, session, last_event, key, headers, max_size)
            .await?;
        Ok(self.hide_in(events))
    }
}
