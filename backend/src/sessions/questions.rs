use futures_util::Stream;
use rmcp::{
    RoleServer,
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
use std::io;

type Inner = LocalSessionManager;

#[derive(Default)]
pub struct Sessions(Inner);

impl SessionManager for Sessions {
    type Error = LocalSessionManagerError;
    type Transport = Renumbered<<Inner as SessionManager>::Transport>;

    async fn create_session(&self) -> Result<(SessionId, Self::Transport), Self::Error> {
        let first = random_first_number()?;
        let (id, transport) = self.0.create_session().await?;
        Ok((id, Renumbered { transport, first }))
    }

    async fn restore_session(
        &self,
        id: SessionId,
    ) -> Result<RestoreOutcome<Self::Transport>, Self::Error> {
        let first = random_first_number()?;
        Ok(match self.0.restore_session(id).await? {
            RestoreOutcome::Restored(transport) => {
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
        self.0.initialize_session(id, message).await
    }

    async fn has_session(&self, id: &SessionId) -> Result<bool, Self::Error> {
        self.0.has_session(id).await
    }

    fn is_session_gone(&self, error: &Self::Error) -> bool {
        self.0.is_session_gone(error)
    }

    async fn close_session(&self, id: &SessionId) -> Result<(), Self::Error> {
        self.0.close_session(id).await
    }

    async fn create_stream(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        self.0.create_stream(id, message).await
    }

    async fn accept_message(
        &self,
        id: &SessionId,
        message: ClientJsonRpcMessage,
    ) -> Result<(), Self::Error> {
        self.0.accept_message(id, message).await
    }

    async fn create_standalone_stream(
        &self,
        id: &SessionId,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        self.0.create_standalone_stream(id).await
    }

    async fn resume(
        &self,
        id: &SessionId,
        last_event_id: String,
    ) -> Result<impl Stream<Item = ServerSseMessage> + Send + Sync + 'static, Self::Error> {
        self.0.resume(id, last_event_id).await
    }
}

fn random_first_number() -> Result<i64, SessionError> {
    let random = getrandom::u64().map_err(io::Error::other)?;
    // JavaScript rounds whole numbers from 2^53 on.
    Ok((random >> 12).cast_signed())
}

// rmcp numbers a session's questions from 0, and again from 0 when it restores the session.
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
        let sessions = Sessions::default();
        let ended = sessions.create_standalone_stream(&"ended".into()).await;
        assert!(sessions.is_session_gone(&ended.err().unwrap()));
    }
}
