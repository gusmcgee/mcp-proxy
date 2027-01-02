use super::{
    Connection,
    odd_answers::OneAnswer,
    own_name,
    questions::{ASKS, is_a_form},
};
use crate::prompts;
use rmcp::{
    ClientHandler, ErrorData, RoleClient,
    model::{
        ClientConfig, ClientRequest, CustomRequest, CustomResult, ElicitResult, ElicitationAction,
        ErrorCode, ProgressNotificationParam, ProgressToken, ProtocolVersion, RequestId,
    },
    service::{
        InboundStreamOrigin, NotificationContext, PeerRequestOptions, RequestContext,
        RequestHandle, ServiceError,
    },
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, mpsc, oneshot, watch},
    time::timeout,
};

const MAX_UNREAD: usize = 16;
const PATIENCE_TO_CANCEL: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Listener {
    shows_forms: bool,
    oldest_call_first: Mutex<Vec<Waiting>>,
}

#[derive(Clone)]
struct Waiting {
    id: RequestId,
    tool: String,
    progress_token: ProgressToken,
    hears: mpsc::Sender<Heard>,
    is_asked: mpsc::Sender<Question>,
    open_questions: watch::Sender<usize>,
}

pub enum Heard {
    Progress(ProgressNotificationParam),
}

pub struct Question {
    pub names_its_call: bool,
    pub asked_by_one_of: Vec<String>,
    form: Value,
    answer: oneshot::Sender<ElicitResult>,
}

pub struct Shown(Option<oneshot::Sender<ElicitResult>>);

pub struct Sent {
    pub request: RequestHandle<RoleClient>,
    pub heard: mpsc::Receiver<Heard>,
    pub questions: mpsc::Receiver<Question>,
    pub open_questions: watch::Receiver<usize>,
    answer: OneAnswer,
}

impl Listener {
    pub fn new(shows_forms: bool) -> Self {
        Self {
            shows_forms,
            ..Self::default()
        }
    }

    async fn that_may_have_asked(&self, origin: Option<&InboundStreamOrigin>) -> Vec<Waiting> {
        let waiting = self.oldest_call_first.lock().await;
        let may_have_asked = waiting.iter().filter(|call| match origin {
            Some(InboundStreamOrigin::OutboundRequest(id)) => call.id == *id,
            Some(InboundStreamOrigin::Unassociated) | None => true,
        });
        let still_wait = may_have_asked.filter(|call| !call.is_asked.is_closed());
        still_wait.cloned().collect()
    }
}

pub fn cancel() -> ElicitResult {
    ElicitResult::new(ElicitationAction::Cancel)
}

fn as_result(answer: &ElicitResult) -> CustomResult {
    CustomResult::new(json!(answer))
}

impl Question {
    pub fn show(self) -> (Value, Shown) {
        (self.form, Shown(Some(self.answer)))
    }
}

impl Shown {
    pub fn answer(mut self, answer: ElicitResult) {
        self.send(answer);
    }

    pub async fn is_taken_back(&mut self) {
        if let Some(answer) = &mut self.0 {
            answer.closed().await;
        }
    }

    fn send(&mut self, answer: ElicitResult) {
        if let Some(server) = self.0.take()
            && server.send(answer).is_err()
        {
            tracing::debug!("A server took its question back before the answer came.");
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.send(cancel());
    }
}

struct OpenFor<'a>(&'a Waiting);

impl<'a> OpenFor<'a> {
    fn new(call: &'a Waiting) -> Self {
        call.open_questions.send_modify(|open| *open += 1);
        Self(call)
    }
}

impl Drop for OpenFor<'_> {
    fn drop(&mut self) {
        self.0.open_questions.send_modify(|open| *open -= 1);
    }
}

impl Connection {
    pub async fn send(
        &self,
        tool: &str,
        request: ClientRequest,
        options: PeerRequestOptions,
    ) -> Result<Sent, ServiceError> {
        let mut waiting = self.service().oldest_call_first.lock().await;
        let request = self.send_request_with_option(request, options).await?;
        let (hears, heard) = mpsc::channel(MAX_UNREAD);
        let (is_asked, questions) = mpsc::channel(MAX_UNREAD);
        let (counts_questions, open_questions) = watch::channel(0);
        waiting.retain(|call| !call.hears.is_closed());
        waiting.push(Waiting {
            id: request.id.clone(),
            tool: tool.to_owned(),
            progress_token: request.progress_token.clone(),
            hears,
            is_asked,
            open_questions: counts_questions,
        });
        let answer = self.noted.of(request.id.clone());
        Ok(Sent {
            request,
            heard,
            questions,
            open_questions,
            answer,
        })
    }
}

impl Sent {
    pub fn answer_was_too_large(&self) -> bool {
        self.answer.was_too_large()
    }

    pub fn answer_named_no_request(&self) -> bool {
        self.answer.named_no_request()
    }

    pub fn cancel_in_the_background(self, connection: Arc<Connection>, reason: &'static str) {
        tokio::spawn(async move {
            let cancelling = self.request.cancel(Some(reason.to_owned()));
            if !matches!(timeout(PATIENCE_TO_CANCEL, cancelling).await, Ok(Ok(()))) {
                tracing::info!("A server couldn't be told that a call was cancelled.");
            }
            drop(connection);
        });
    }
}

impl ClientHandler for Listener {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(prompts::capabilities(self.shows_forms), own_name())
            .with_protocol_version(ProtocolVersion::V_2025_11_25)
    }

    async fn on_custom_request(
        &self,
        asked: CustomRequest,
        context: RequestContext<RoleClient>,
    ) -> Result<CustomResult, ErrorData> {
        if asked.method != ASKS {
            let what = asked.method;
            return Err(ErrorData::new(ErrorCode::METHOD_NOT_FOUND, what, None));
        }
        let form = asked.params.filter(|_| self.shows_forms);
        let Some(form) = form.filter(is_a_form) else {
            let what = "this app doesn't show such questions";
            return Err(ErrorData::invalid_params(what, None));
        };
        let origin = context.extensions.get::<InboundStreamOrigin>();
        let may_have_asked = self.that_may_have_asked(origin).await;
        let _open: Vec<_> = may_have_asked.iter().map(OpenFor::new).collect();
        let tools: Vec<_> = may_have_asked
            .iter()
            .map(|call| call.tool.clone())
            .collect();
        for call in &may_have_asked {
            let (answer, answered) = oneshot::channel();
            let question = Question {
                names_its_call: matches!(origin, Some(InboundStreamOrigin::OutboundRequest(_))),
                asked_by_one_of: tools.clone(),
                form: form.clone(),
                answer,
            };
            let answer_if_shown = async {
                call.is_asked.send(question).await.ok()?;
                answered.await.ok()
            };
            tokio::select! {
                biased;
                () = context.ct.cancelled() => break,
                answer = answer_if_shown => if let Some(answer) = answer {
                    return Ok(as_result(&answer));
                }
            }
        }
        Ok(as_result(&cancel()))
    }

    async fn on_progress(
        &self,
        progress: ProgressNotificationParam,
        _: NotificationContext<RoleClient>,
    ) {
        let waiting = self.oldest_call_first.lock().await;
        let call = waiting
            .iter()
            .find(|call| call.progress_token == progress.progress_token);
        if let Some(call) = call
            && call.hears.try_send(Heard::Progress(progress)).is_err()
        {
            tracing::debug!("Progress came for a call that has ended or has much to read.");
        }
    }
}
