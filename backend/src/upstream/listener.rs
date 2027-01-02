use super::{Connection, odd_answers::OneAnswer, own_name};
use crate::prompts;
use rmcp::{
    ClientHandler, RoleClient,
    model::{
        ClientConfig, ClientRequest, ProgressNotificationParam, ProgressToken, ProtocolVersion,
    },
    service::{NotificationContext, PeerRequestOptions, RequestHandle, ServiceError},
};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{Mutex, mpsc},
    time::timeout,
};

const MAX_UNREAD: usize = 16;
const PATIENCE_TO_CANCEL: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Listener {
    oldest_call_first: Mutex<Vec<Waiting>>,
}

struct Waiting {
    progress_token: ProgressToken,
    hears: mpsc::Sender<Heard>,
}

pub enum Heard {
    Progress(ProgressNotificationParam),
}

pub struct Sent {
    pub request: RequestHandle<RoleClient>,
    pub heard: mpsc::Receiver<Heard>,
    answer: OneAnswer,
}

impl Connection {
    pub async fn send(
        &self,
        request: ClientRequest,
        options: PeerRequestOptions,
    ) -> Result<Sent, ServiceError> {
        let mut waiting = self.service().oldest_call_first.lock().await;
        let request = self.send_request_with_option(request, options).await?;
        let (hears, heard) = mpsc::channel(MAX_UNREAD);
        waiting.retain(|call| !call.hears.is_closed());
        waiting.push(Waiting {
            progress_token: request.progress_token.clone(),
            hears,
        });
        let answer = self.noted.of(request.id.clone());
        Ok(Sent {
            request,
            heard,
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
        ClientConfig::new(prompts::capabilities_without_an_app(), own_name())
            .with_protocol_version(ProtocolVersion::V_2025_11_25)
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
