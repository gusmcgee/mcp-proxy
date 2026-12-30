//! Sessions whose questions never have the number of an earlier one.
//!
//! The library numbers the questions of a session from 0, and again from 0 when it brings the session back. A yes from
//! before would then answer another question. So whenever a session gets into memory, its numbers start somewhere else.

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

/// The library's own sessions, except for the numbers.
#[derive(Default)]
pub struct Sessions(Inner);

impl SessionManager for Sessions {
    type Error = LocalSessionManagerError;
    type Transport = Numbered<<Inner as SessionManager>::Transport>;

    async fn create_session(&self) -> Result<(SessionId, Self::Transport), Self::Error> {
        let first = first()?;
        let (id, transport) = self.0.create_session().await?;
        Ok((id, Numbered { transport, first }))
    }

    async fn restore_session(
        &self,
        id: SessionId,
    ) -> Result<RestoreOutcome<Self::Transport>, Self::Error> {
        let first = first()?;
        Ok(match self.0.restore_session(id).await? {
            RestoreOutcome::Restored(transport) => {
                RestoreOutcome::Restored(Numbered { transport, first })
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

    /// The library's answer without this is always no. Then a session that ends during a request isn't brought back.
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

/// Where the numbers start this time. Apps in JavaScript can't tell larger numbers apart.
fn first() -> Result<i64, SessionError> {
    let random = getrandom::u64().map_err(io::Error::other)?;
    Ok((random >> 12).cast_signed())
}

/// Adds `first` to the numbers of our requests on their way out, and takes it off the answers.
///
/// The library also names one when it takes a question back. It only does that after a time limit, and we set none.
pub struct Numbered<T> {
    transport: T,
    first: i64,
}

impl<T: Transport<RoleServer>> Transport<RoleServer> for Numbered<T> {
    type Error = T::Error;

    fn send(
        &mut self,
        mut message: ServerJsonRpcMessage,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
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
        // Some apps answer with the number as text.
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
