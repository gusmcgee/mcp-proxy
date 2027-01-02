use crate::clock;
use futures_util::{Stream, StreamExt, stream};
use rmcp::{
    ErrorData, RoleServer,
    model::{
        ClientJsonRpcMessage, JsonRpcMessage, NumberOrString, RequestId, ServerJsonRpcMessage,
    },
    transport::{
        Transport,
        common::server_side_http::{ServerSseMessage, SessionId},
        streamable_http_server::session::{
            RestoreOutcome, SessionManager,
            local::{LocalSessionManager, LocalSessionManagerError, SessionError},
        },
    },
};
use std::{collections::HashMap, io};
use tokio::sync::RwLock;
use url::form_urlencoded;

type Inner = LocalSessionManager;

const PROXY_ENDED: &str = "The proxy ended without warning before the answer came, so it isn't known whether the call \
                           went through. Check that before you try again.";

const ANSWER_IS_GONE: &str = "The connection to the proxy broke off before the answer came, so it isn't known \
                              whether the call went through. Check that before you try again.";

pub struct Sessions {
    inner: Inner,
    run_began_at: i128,
    // rmcp numbers a session's events and questions from 0, and again from 0 when it restores the session.
    lives: RwLock<HashMap<SessionId, i64>>,
}

impl Sessions {
    pub fn new() -> Self {
        Self {
            inner: Inner::default(),
            run_began_at: clock::now().unix_timestamp_nanos(),
            lives: RwLock::default(),
        }
    }
}

impl SessionManager for Sessions {
    type Error = LocalSessionManagerError;
    type Transport = Renumbered<<Inner as SessionManager>::Transport>;

    async fn create_session(&self) -> Result<(SessionId, Self::Transport), Self::Error> {
        let first = random_first_number()?;
        let (id, transport) = self.inner.create_session().await?;
        self.lives.write().await.insert(id.clone(), first);
        Ok((id, Renumbered { transport, first }))
    }

    async fn restore_session(
        &self,
        id: SessionId,
    ) -> Result<RestoreOutcome<Self::Transport>, Self::Error> {
        let first = random_first_number()?;
        let mut lives = self.lives.write().await;
        Ok(match self.inner.restore_session(id.clone()).await? {
            RestoreOutcome::Restored(transport) => {
                lives.insert(id, first);
                RestoreOutcome::Restored(Renumbered { transport, first })
            }
            RestoreOutcome::AlreadyPresent => RestoreOutcome::AlreadyPresent,
            _ => RestoreOutcome::NotSupported,
        })
    }

    async fn initialize_session(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<ServerJsonRpcMessage, Self::Error> {
        self.inner.initialize_session(id, message).await
    }

    async fn has_session(&self, id: &SessionId) -> Result<bool, Self::Error> {
        self.inner.has_session(id).await
    }

    fn is_session_gone(&self, error: &Self::Error) -> bool {
        self.inner.is_session_gone(error)
    }

    async fn close_session(&self, id: &SessionId) -> Result<(), Self::Error> {
        self.lives.write().await.remove(id);
        self.inner.close_session(id).await
    }

    async fn create_stream(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        let life = self.lives.read().await.get(id).copied();
        let life = life.ok_or_else(|| LocalSessionManagerError::SessionNotFound(id.clone()))?;
        let request = match &message {
            JsonRpcMessage::Request(request) => Some(request.id.clone()),
            _ => None,
        };
        let events = self.inner.create_stream(id, message).await?;
        Ok(match request {
            Some(request) => {
                let run = self.run_began_at;
                Origin { run, life, request }.marks(events).left_stream()
            }
            None => events.right_stream(),
        })
    }

    async fn accept_message(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<(), Self::Error> {
        self.inner.accept_message(id, message).await
    }

    async fn create_standalone_stream(
        &self,
        id: &SessionId,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        self.inner.create_standalone_stream(id).await
    }

    async fn resume(
        &self,
        id: &SessionId,
        last_event_id: String,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        let Some((number, origin)) = Origin::split_off(&last_event_id) else {
            return Ok(self.inner.resume(id, last_event_id).await?.left_stream());
        };
        if self.lives.read().await.get(id) == Some(&origin.life)
            && let Ok(events) = self.inner.resume(id, number.to_owned()).await
        {
            return Ok(origin.marks(events).left_stream().right_stream());
        }
        let why = if origin.run == self.run_began_at {
            ANSWER_IS_GONE
        } else {
            PROXY_ENDED
        };
        let error = ErrorData::internal_error(why, None);
        let answer = ServerJsonRpcMessage::error(error, Some(origin.request));
        let answer = stream::iter([ServerSseMessage::from_message(answer)]);
        Ok(answer.right_stream().right_stream())
    }
}

struct Origin {
    run: i128,
    life: i64,
    request: RequestId,
}

impl Origin {
    fn marks(
        self,
        events: impl Stream<Item = ServerSseMessage> + Send + Sync + 'static,
    ) -> impl Stream<Item = ServerSseMessage> + Send + Sync + 'static {
        let request = serde_json::to_string(&self.request).unwrap_or_default();
        let request: String = form_urlencoded::byte_serialize(request.as_bytes()).collect();
        let mark = format!("/{}/{}/{request}", self.run, self.life);
        events.map(move |mut event| {
            if let Some(id) = &mut event.event_id {
                id.push_str(&mark);
            }
            event
        })
    }

    fn split_off(event_id: &str) -> Option<(&str, Self)> {
        let (rest, request) = event_id.rsplit_once('/')?;
        let (rest, life) = rest.rsplit_once('/')?;
        let (number, run) = rest.rsplit_once('/')?;
        let (request, _) = form_urlencoded::parse(request.as_bytes()).next()?;
        let origin = Self {
            run: run.parse().ok()?,
            life: life.parse().ok()?,
            request: serde_json::from_str(&request).ok()?,
        };
        Some((number, origin))
    }
}

fn random_first_number() -> Result<i64, SessionError> {
    let random = getrandom::u64().map_err(io::Error::other)?;
    // JavaScript rounds whole numbers from 2^53 on.
    Ok((random >> 12).cast_signed())
}

pub struct Renumbered<T> {
    transport: T,
    first: i64,
}

impl<T: Transport<RoleServer>> Transport<RoleServer> for Renumbered<T> {
    type Error = T::Error;

    fn send(
        &mut self,
        mut message: ServerJsonRpcMessage,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        // rmcp also sends a question's number in `notifications/cancelled`, but only if the question has a time limit.
        if let JsonRpcMessage::Request(request) = &mut message {
            add(&mut request.id, self.first);
        }
        self.transport.send(message)
    }

    async fn receive(&mut self) -> Option<ClientJsonRpcMessage> {
        let mut message = self.transport.receive().await?;
        match &mut message {
            JsonRpcMessage::Response(answer) => add(&mut answer.id, -self.first),
            JsonRpcMessage::Error(error) => {
                if let Some(id) = &mut error.id {
                    add(id, -self.first);
                }
            }
            _ => (),
        }
        Some(message)
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.transport.close().await
    }
}

fn add(id: &mut RequestId, number: i64) {
    let old = match id {
        NumberOrString::Number(old) => Some(*old),
        // Some apps send a question's number back as text.
        NumberOrString::String(old) => old.parse().ok(),
    };
    if let Some(old) = old {
        *id = NumberOrString::Number(old.wrapping_add(number));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_ended_session_is_known_to_be_gone() {
        let sessions = Sessions::new();
        let ended = sessions.create_standalone_stream(&"ended".into()).await;
        assert!(sessions.is_session_gone(&ended.err().unwrap()));
    }
}
