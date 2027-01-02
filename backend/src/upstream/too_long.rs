use futures_util::StreamExt;
use reqwest::{
    StatusCode,
    header::{HeaderName, HeaderValue},
};
use rmcp::{
    model::ClientJsonRpcMessage,
    transport::{
        common::client_side_sse::BoxedSseResponse,
        streamable_http_client::{
            StreamableHttpClient, StreamableHttpError, StreamableHttpPostResponse,
            StreamableHttpResponseLimits,
        },
    },
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
};
use tokio::{select, sync::watch};

type Headers = HashMap<HeaderName, HeaderValue>;
type Answer<T> = Result<T, StreamableHttpError<reqwest::Error>>;

// rmcp goes on waiting for a server's first answers when its transport is dropped.
#[derive(Clone)]
pub struct InUse(watch::Receiver<()>);

pub type EndsUseWhenDropped = watch::Sender<()>;

impl InUse {
    pub fn until_dropped() -> (EndsUseWhenDropped, Self) {
        let (guard, in_use) = watch::channel(());
        (guard, Self(in_use))
    }

    async fn ends(mut self) {
        while self.0.changed().await.is_ok() {}
    }
}

// rmcp reports an event over the limit like a connection that broke off.
#[derive(Clone)]
pub struct NotesTooLongAnswers {
    client: reqwest::Client,
    one_was_too_long: Arc<AtomicBool>,
    in_use: InUse,
}

impl NotesTooLongAnswers {
    pub fn new(client: reqwest::Client, one_was_too_long: Arc<AtomicBool>, in_use: InUse) -> Self {
        Self {
            client,
            one_was_too_long,
            in_use,
        }
    }

    fn note(&self, events: BoxedSseResponse) -> BoxedSseResponse {
        let one_was_too_long = Arc::clone(&self.one_was_too_long);
        let note = move |event: &Result<_, _>| {
            if event.as_ref().is_err_and(is_over_the_limit) {
                one_was_too_long.store(true, SeqCst);
            }
        };
        events.inspect(note).boxed()
    }
}

// rmcp keeps the type of this error to itself.
fn is_over_the_limit(error: &impl ToString) -> bool {
    let text = error.to_string();
    text.contains("SSE event exceeded the maximum size")
}

fn has_forgotten(error: &reqwest::Error) -> bool {
    matches!(
        error.status(),
        Some(StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND)
    )
}

impl StreamableHttpClient for NotesTooLongAnswers {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session: Option<Arc<str>>,
        key: Option<String>,
        headers: Headers,
    ) -> Answer<StreamableHttpPostResponse> {
        self.client
            .post_message(uri, message, session, key, headers)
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
    ) -> Answer<StreamableHttpPostResponse> {
        let posting = self
            .client
            .post_message_with_response_limits(uri, message, session, key, headers, limits);
        let answer = select! {
            answer = posting => answer,
            () = self.in_use.clone().ends() => Err(StreamableHttpError::TransportChannelClosed),
        };
        match answer {
            Ok(StreamableHttpPostResponse::Sse(events, session)) => {
                let events = events.take_until(self.in_use.clone().ends()).boxed();
                Ok(StreamableHttpPostResponse::Sse(self.note(events), session))
            }
            Err(error @ StreamableHttpError::ResponseBodyTooLarge { .. }) => {
                self.one_was_too_long.store(true, SeqCst);
                Err(error)
            }
            other => other,
        }
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session: Arc<str>,
        key: Option<String>,
        headers: Headers,
    ) -> Answer<()> {
        self.client.delete_session(uri, session, key, headers).await
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session: Option<Arc<str>>,
        last_event: Option<String>,
        key: Option<String>,
        headers: Headers,
    ) -> Answer<BoxedSseResponse> {
        self.client
            .get_stream(uri, session, last_event, key, headers)
            .await
    }

    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session: Option<Arc<str>>,
        last_event: Option<String>,
        key: Option<String>,
        headers: Headers,
        longest: usize,
    ) -> Answer<BoxedSseResponse> {
        let goes_on = last_event.is_some();
        let events = self
            .client
            .get_stream_with_max_sse_event_size(uri, session, last_event, key, headers, longest)
            .await;
        match events {
            Ok(events) => Ok(self.note(events)),
            // rmcp asks again without end.
            Err(StreamableHttpError::Client(error)) if goes_on && has_forgotten(&error) => {
                Err(StreamableHttpError::SessionExpired)
            }
            Err(error) => Err(error),
        }
    }
}
