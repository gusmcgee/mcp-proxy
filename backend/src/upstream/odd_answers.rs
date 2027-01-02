use super::questions::AsWritten;
use crate::store::Credential;
use futures_util::{Stream, StreamExt};
use reqwest::{
    StatusCode,
    header::{HeaderName, HeaderValue},
};
use rmcp::{
    ErrorData,
    model::{
        ClientJsonRpcMessage, ClientNotification, ClientRequest, JsonRpcError, JsonRpcMessage,
        JsonRpcNotification, JsonRpcRequest, RequestId,
    },
    transport::{
        common::client_side_sse::BoxedSseResponse,
        streamable_http_client::{
            StreamableHttpClient, StreamableHttpError, StreamableHttpPostResponse,
            StreamableHttpResponseLimits,
        },
    },
};
use secrecy::ExposeSecret;
use std::{
    collections::{HashMap, HashSet},
    error::Error,
    fmt, io,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::{select, sync::watch, time::sleep};

const MORE_TRIES_TO_ANSWER: usize = 3;
const PAUSE_BETWEEN_TRIES: Duration = Duration::from_secs(1);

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

#[derive(Clone, Default)]
pub struct Noted(Arc<Mutex<Seen>>);

#[derive(Default)]
struct Seen {
    last_events: HashMap<RequestId, String>,
    too_large: HashSet<RequestId>,
    unnamed_errors: HashSet<RequestId>,
}

impl Noted {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn too_large(&self, request: &RequestId) {
        self.seen().too_large.insert(request.clone());
    }

    fn unnamed_error(&self, request: &RequestId) {
        self.seen().unnamed_errors.insert(request.clone());
    }

    fn can_be_picked_up_after(&self, event: &str, request: &RequestId) {
        let last_events = &mut self.seen().last_events;
        last_events.insert(request.clone(), event.to_owned());
    }

    fn request_to_pick_up(&self, event: &str) -> Option<RequestId> {
        let seen = self.seen();
        let mut requests = (seen.last_events.iter()).filter(|(_, last)| *last == event);
        let (request, _) = requests.next()?;
        requests.next().is_none().then(|| request.clone())
    }

    pub fn any_too_large(&self) -> bool {
        !self.seen().too_large.is_empty()
    }

    pub fn of(&self, request: RequestId) -> OneAnswer {
        let all = self.clone();
        OneAnswer { request, all }
    }
}

pub struct OneAnswer {
    request: RequestId,
    all: Noted,
}

impl OneAnswer {
    pub fn was_too_large(&self) -> bool {
        self.all.seen().too_large.contains(&self.request)
    }

    pub fn named_no_request(&self) -> bool {
        self.all.seen().unnamed_errors.contains(&self.request)
    }
}

impl Drop for OneAnswer {
    fn drop(&mut self) {
        let mut seen = self.all.seen();
        seen.last_events.remove(&self.request);
        seen.too_large.remove(&self.request);
        seen.unnamed_errors.remove(&self.request);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum SeparateStream {
    NotOpenYet,
    OpenOrNotOffered,
    Lost,
}

#[derive(Clone)]
pub struct CatchesOddAnswers {
    client: reqwest::Client,
    an_error_named_no_request: Arc<AtomicBool>,
    noted: Noted,
    separate_stream: watch::Sender<SeparateStream>,
    credential: watch::Receiver<Credential>,
    as_written: AsWritten,
    in_use: InUse,
}

impl CatchesOddAnswers {
    pub fn new(
        client: reqwest::Client,
        noted: Noted,
        an_error_named_no_request: Arc<AtomicBool>,
        separate_stream: watch::Sender<SeparateStream>,
        credential: watch::Receiver<Credential>,
        as_written: AsWritten,
        in_use: InUse,
    ) -> Self {
        Self {
            client,
            noted,
            an_error_named_no_request,
            separate_stream,
            credential,
            as_written,
            in_use,
        }
    }

    fn newest(&self, access: Option<String>) -> Option<String> {
        match &*self.credential.borrow() {
            Credential::SignIn(now) => Some(now.tokens.access.expose_secret().to_owned()),
            Credential::Open | Credential::Key { .. } => access,
        }
    }

    // rmcp reports an event over the limit like a connection that broke off.
    fn note(&self, events: BoxedSseResponse, answers: Option<RequestId>) -> BoxedSseResponse {
        let as_written = self.as_written.clone();
        let note_question = move |event: &<BoxedSseResponse as Stream>::Item| {
            let text = event.as_ref().ok().and_then(|event| event.data.as_ref());
            text.into_iter().for_each(|text| as_written.note(text));
        };
        let events = events.inspect(note_question).boxed();
        let Some(answers) = answers else {
            return events;
        };
        let noted = self.noted.clone();
        let events = events.inspect(move |event| match event {
            Ok(event) => {
                if let Some(id) = &event.id {
                    noted.can_be_picked_up_after(id, &answers);
                }
            }
            Err(error) if is_over_the_limit(error) => noted.too_large(&answers),
            Err(_) => {}
        });
        events.boxed()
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

#[derive(Debug)]
pub struct ErrorForNoRequest(pub ErrorData);

impl fmt::Display for ErrorForNoRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("the server's error doesn't name the request")
    }
}

impl Error for ErrorForNoRequest {}

fn asks_about_the_server(asked: &JsonRpcRequest<ClientRequest>) -> Option<RequestId> {
    let is_a_call = matches!(asked.request, ClientRequest::CallToolRequest(_));
    (!is_a_call).then(|| asked.id.clone())
}

fn is_initialized(sent: &JsonRpcNotification<ClientNotification>) -> bool {
    matches!(
        sent.notification,
        ClientNotification::InitializedNotification(_)
    )
}

fn doesnt_name(asked: &RequestId, error: &JsonRpcError) -> bool {
    let named = error.id.as_ref().map(ToString::to_string);
    named != Some(asked.to_string())
}

impl StreamableHttpClient for CatchesOddAnswers {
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
            .post_message(uri, message, session, self.newest(key), headers)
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
        let request = match &message {
            JsonRpcMessage::Request(asked) => Some(asked.id.clone()),
            _ => None,
        };
        let (asked, says_it_started) = match &message {
            JsonRpcMessage::Request(asked) => (asks_about_the_server(asked), false),
            JsonRpcMessage::Notification(sent) => (None, is_initialized(sent)),
            _ => (None, false),
        };
        let starts = matches!(&message, JsonRpcMessage::Request(asked)
            if matches!(asked.request, ClientRequest::InitializeRequest(_)));
        let post = |message| {
            let (uri, session, headers) = (uri.clone(), session.clone(), headers.clone());
            let key = self.newest(key.clone());
            self.client
                .post_message_with_response_limits(uri, message, session, key, headers, limits)
        };
        let posting = async {
            if matches!(message, JsonRpcMessage::Response(_)) {
                for _ in 0..MORE_TRIES_TO_ANSWER {
                    if let Ok(answer) = post(message.clone()).await {
                        return Ok(answer);
                    }
                    sleep(PAUSE_BETWEEN_TRIES).await;
                }
            }
            post(message).await
        };
        let answer = select! {
            answer = posting => answer,
            () = self.in_use.clone().ends() => Err(StreamableHttpError::TransportChannelClosed),
        };
        if let Ok(
            StreamableHttpPostResponse::Json(_, None) | StreamableHttpPostResponse::Sse(_, None),
        ) = &answer
            && starts
        {
            // rmcp opens this stream only for a server that gives a session.
            self.separate_stream
                .send_replace(SeparateStream::OpenOrNotOffered);
        }
        match answer {
            // rmcp loses the reason when this message fails. The next one gets the same answer.
            _ if says_it_started => Ok(StreamableHttpPostResponse::Accepted),
            Ok(StreamableHttpPostResponse::Json(JsonRpcMessage::Error(error), _))
                if asked.is_some_and(|asked| doesnt_name(&asked, &error)) =>
            {
                Err(io::Error::other(ErrorForNoRequest(error.error)).into())
            }
            Ok(StreamableHttpPostResponse::Sse(events, session)) => {
                let events = events.take_until(self.in_use.clone().ends()).boxed();
                Ok(StreamableHttpPostResponse::Sse(
                    self.note(events, request),
                    session,
                ))
            }
            // rmcp fills in the request's id.
            Ok(StreamableHttpPostResponse::Json(JsonRpcMessage::Error(error), session))
                if error.id.is_none() =>
            {
                self.an_error_named_no_request.store(true, SeqCst);
                if let Some(request) = request {
                    self.noted.unnamed_error(&request);
                }
                let error = JsonRpcMessage::Error(error);
                Ok(StreamableHttpPostResponse::Json(error, session))
            }
            Err(error @ StreamableHttpError::ResponseBodyTooLarge { .. }) => {
                if let Some(request) = request {
                    self.noted.too_large(&request);
                }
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
        self.client
            .delete_session(uri, session, self.newest(key), headers)
            .await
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
            .get_stream(uri, session, last_event, self.newest(key), headers)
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
        let answers = last_event
            .as_deref()
            .and_then(|event| self.noted.request_to_pick_up(event));
        let goes_on = last_event.is_some();
        let is_first = *self.separate_stream.borrow() == SeparateStream::NotOpenYet;
        let events = self
            .client
            .get_stream_with_max_sse_event_size(
                uri,
                session,
                last_event,
                self.newest(key),
                headers,
                longest,
            )
            .await;
        let events = match events {
            // rmcp asks again without end.
            Err(StreamableHttpError::Client(error)) if goes_on && has_forgotten(&error) => {
                Err(StreamableHttpError::SessionExpired)
            }
            events => events,
        };
        match &events {
            Ok(_) | Err(StreamableHttpError::ServerDoesNotSupportSse) => {
                if is_first {
                    self.separate_stream
                        .send_replace(SeparateStream::OpenOrNotOffered);
                }
            }
            // rmcp never opens the stream again after these.
            Err(error) if is_first || matches!(error, StreamableHttpError::SessionExpired) => {
                self.separate_stream.send_replace(SeparateStream::Lost);
            }
            Err(_) => {}
        }
        let separate_stream = self.separate_stream.clone();
        let note = move |event: &Result<_, _>| {
            if event.as_ref().is_err_and(is_over_the_limit) {
                separate_stream.send_replace(SeparateStream::Lost);
            }
        };
        Ok(self.note(events?.inspect(note).boxed(), answers))
    }
}
