use super::{Connection, Speaks, connect, odd_answers::SeparateStream};
use crate::{
    clock,
    store::{Login, Store},
    upstream::{Clients, Failure},
};
use rmcp::{
    model::{ClientRequest, ErrorCode, PingRequest},
    service::ServiceError,
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use tokio::{sync, time::timeout};

const KEPT_WITHOUT_A_CALL: Duration = Duration::from_mins(30);
const PATIENCE_WITH_A_PING: Duration = Duration::from_secs(5);
const PATIENCE_WITH_THE_SEPARATE_STREAM: Duration = Duration::from_secs(2);

#[derive(Clone, Eq, Hash, PartialEq)]
pub struct Place {
    pub app_session: String,
    pub login: i64,
}

type Shared = Arc<sync::Mutex<Option<Kept>>>;

#[derive(Default)]
pub struct KeptConnections(Mutex<HashMap<Place, Shared>>);

struct Kept {
    connection: Arc<Connection>,
    access_version: i32,
    last_used: Duration,
}

impl KeptConnections {
    pub async fn get(
        &self,
        clients: &Clients,
        app_session: &str,
        login: &Login,
        shows_forms: bool,
    ) -> Result<Arc<Connection>, Failure> {
        let place = Place {
            app_session: app_session.to_owned(),
            login: login.id,
        };
        let shared = Arc::clone(self.places().entry(place).or_default());
        let mut shared = shared.lock().await;
        if let Some(kept) = &mut *shared
            && kept.access_version == login.access_version
        {
            kept.connection.use_renewed_access(login);
            if still_works(&kept.connection).await {
                kept.last_used = clock::running();
                return Ok(Arc::clone(&kept.connection));
            }
        }
        *shared = None;
        let connection = Arc::new(connect(clients, login, shows_forms).await?);
        if connection.speaks == Speaks::Old {
            until_the_server_can_ask(&connection).await;
            *shared = Some(Kept {
                connection: Arc::clone(&connection),
                access_version: login.access_version,
                last_used: clock::running(),
            });
        }
        Ok(connection)
    }

    pub async fn close_unused(&self, store: &Store) -> anyhow::Result<()> {
        let mut unneeded: HashSet<Place> = self.places().keys().cloned().collect();
        if unneeded.is_empty() {
            return Ok(());
        }
        for place in store.still_needed(&unneeded).await? {
            unneeded.remove(&place);
        }
        let now = clock::running();
        self.places().retain(|place, shared| {
            if Arc::strong_count(shared) > 1 {
                return true;
            }
            let last_used = (shared.try_lock().ok())
                .and_then(|shared| shared.as_ref().map(|kept| kept.last_used));
            last_used.is_some_and(|last_used| {
                !unneeded.contains(place) && now.saturating_sub(last_used) < KEPT_WITHOUT_A_CALL
            })
        });
        Ok(())
    }

    fn places(&self) -> MutexGuard<'_, HashMap<Place, Shared>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn has_a_call(connection: &Arc<Connection>) -> bool {
    Arc::strong_count(connection) > 1
}

async fn still_works(connection: &Arc<Connection>) -> bool {
    if *connection.separate_stream.borrow() == SeparateStream::Lost
        || connection.an_error_named_no_request()
    {
        return false;
    }
    let ping = ClientRequest::PingRequest(PingRequest::default());
    match timeout(PATIENCE_WITH_A_PING, connection.send_request(ping)).await {
        Ok(Ok(_)) => true,
        // rmcp uses this code when it answers in the place of a server that has gone.
        Ok(Err(ServiceError::McpError(error))) => error.code != ErrorCode::INTERNAL_ERROR,
        Ok(Err(_)) => false,
        Err(_) => has_a_call(connection),
    }
}

async fn until_the_server_can_ask(connection: &Connection) {
    let mut stream = connection.separate_stream.subscribe();
    let answered = stream.wait_for(|stream| *stream != SeparateStream::NotOpenYet);
    let in_time = timeout(PATIENCE_WITH_THE_SEPARATE_STREAM, answered).await;
    if in_time.is_err() {
        tracing::info!("A server hasn't opened the stream for its questions yet.");
    }
}
