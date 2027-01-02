use rmcp::{
    RoleClient,
    model::{
        ConstString, CustomRequest, ElicitationCreateRequestMethod, GetExtensions, JsonRpcMessage,
        RequestId, ServerRequest,
    },
    service::{RxJsonRpcMessage, TxJsonRpcMessage},
    transport::Transport,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    mem::take,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

pub const ASKS: &str = ElicitationCreateRequestMethod::VALUE;

#[derive(Clone, Default)]
pub struct AsWritten(Arc<Mutex<HashMap<RequestId, Value>>>);

impl AsWritten {
    fn questions(&self) -> MutexGuard<'_, HashMap<RequestId, Value>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn note(&self, text: &str) {
        // JSON may also write the method as `elicitation\/create`.
        if !text.contains("elicitation") {
            return;
        }
        if let Ok(mut message) = serde_json::from_str::<Value>(text)
            && message["method"] == ASKS
            && let Ok(id) = RequestId::deserialize(&message["id"])
        {
            self.questions().insert(id, message["params"].take());
        }
    }
}

// rmcp drops what it doesn't know from a form, or the whole question.
pub struct KeepsQuestions<T> {
    pub transport: T,
    pub as_written: AsWritten,
}

impl<T: Transport<RoleClient>> Transport<RoleClient> for KeepsQuestions<T> {
    type Error = T::Error;

    fn send(
        &mut self,
        message: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        self.transport.send(message)
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        let mut message = self.transport.receive().await?;
        if let JsonRpcMessage::Request(asked) = &mut message
            && asked.request.method() == ASKS
        {
            let noted = self.as_written.questions().remove(&asked.id);
            let question = noted.unwrap_or_else(|| json!(asked.request)["params"].take());
            let mut as_written = CustomRequest::new(ASKS, Some(question));
            as_written.extensions = take(asked.request.extensions_mut());
            asked.request = ServerRequest::CustomRequest(as_written);
        }
        Some(message)
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.transport.close().await
    }
}

pub fn is_a_form(question: &Value) -> bool {
    let mode = &question["mode"];
    question["requestedSchema"].is_object() && (mode.is_null() || mode == "form")
}
