//! The sessions of apps that speak an older version.

use super::Store;
use crate::{callers::Caller, clock};
use async_trait::async_trait;
use rmcp::transport::streamable_http_server::session::{
    SessionState, SessionStore, SessionStoreError,
};
use time::{Duration, OffsetDateTime};

/// A session that was last used before this has expired.
fn expired() -> OffsetDateTime {
    clock::now() - Duration::weeks(1)
}

impl Store {
    /// Says whose a new session is. Without that, nobody can use it.
    pub async fn give_app_session(&self, id: &str, caller: &Caller) -> anyhow::Result<bool> {
        let given =
            sqlx::query("update app_sessions set caller = $2 where id = $1 and caller is null")
                .bind(id)
                .bind(&caller.0)
                .execute(&self.pool)
                .await?;
        Ok(given.rows_affected() == 1)
    }

    /// Whether this app may use the session. If so, that counts as a use.
    pub async fn use_app_session(&self, id: &str, caller: &Caller) -> anyhow::Result<bool> {
        let used = sqlx::query(
            "update app_sessions set last_used_at = $3
             where id = $1 and caller = $2 and last_used_at > $4",
        )
        .bind(id)
        .bind(&caller.0)
        .bind(clock::now())
        .bind(expired())
        .execute(&self.pool)
        .await?;
        Ok(used.rows_affected() == 1)
    }

    pub async fn delete_expired_app_sessions(&self) -> anyhow::Result<()> {
        sqlx::query("delete from app_sessions where last_used_at <= $1")
            .bind(expired())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

/// The library asks these when it doesn't have a session in memory. It doesn't know whose it is.
#[async_trait]
impl SessionStore for Store {
    async fn load(&self, id: &str) -> Result<Option<SessionState>, SessionStoreError> {
        let state: Option<String> =
            sqlx::query_scalar("select state::text from app_sessions where id = $1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(state
            .map(|state| serde_json::from_str(&state))
            .transpose()?)
    }

    async fn store(&self, id: &str, state: &SessionState) -> Result<(), SessionStoreError> {
        sqlx::query(
            "insert into app_sessions (id, state, last_used_at) values ($1, $2::text::jsonb, $3)",
        )
        .bind(id)
        .bind(serde_json::to_string(state)?)
        .bind(clock::now())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<(), SessionStoreError> {
        sqlx::query("delete from app_sessions where id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
