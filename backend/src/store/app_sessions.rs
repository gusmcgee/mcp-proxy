use super::Store;
use crate::{callers::Caller, clock};
use async_trait::async_trait;
use rmcp::transport::streamable_http_server::session::{
    SessionState, SessionStore, SessionStoreError,
};
use sqlx::types::Json;
use time::{Duration, OffsetDateTime};

fn a_week_ago() -> OffsetDateTime {
    clock::now() - Duration::weeks(1)
}

impl Store {
    pub async fn give_app_session(&self, id: &str, caller: &Caller) -> anyhow::Result<bool> {
        let given =
            sqlx::query("update app_sessions set caller = $2 where id = $1 and caller is null")
                .bind(id)
                .bind(&caller.0)
                .execute(&self.pool)
                .await?;
        Ok(given.rows_affected() == 1)
    }

    pub async fn use_app_session(&self, id: &str, caller: &Caller) -> anyhow::Result<bool> {
        let used = sqlx::query(
            "update app_sessions set last_used_at = $3
             where id = $1 and caller = $2 and last_used_at > $4",
        )
        .bind(id)
        .bind(&caller.0)
        .bind(clock::now())
        .bind(a_week_ago())
        .execute(&self.pool)
        .await?;
        Ok(used.rows_affected() == 1)
    }

    pub async fn still_lets_in(&self, caller: &Caller) -> anyhow::Result<bool> {
        let lets_in = sqlx::query_scalar(
            "select exists (select from app_access where id::text = $1)
               or exists (select from app_keys where 'key-' || encode(hash, 'hex') = $1)",
        )
        .bind(&caller.0)
        .fetch_one(&self.pool)
        .await?;
        Ok(lets_in)
    }

    pub async fn delete_expired_app_sessions(&self) -> anyhow::Result<()> {
        sqlx::query("delete from app_sessions where last_used_at <= $1")
            .bind(a_week_ago())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

// rmcp doesn't say here whose session it is.
#[async_trait]
impl SessionStore for Store {
    async fn load(&self, id: &str) -> Result<Option<SessionState>, SessionStoreError> {
        let state: Option<Json<SessionState>> =
            sqlx::query_scalar("select state from app_sessions where id = $1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(state.map(|Json(state)| state))
    }

    async fn store(&self, id: &str, state: &SessionState) -> Result<(), SessionStoreError> {
        sqlx::query("insert into app_sessions (id, state, last_used_at) values ($1, $2, $3)")
            .bind(id)
            .bind(Json(state))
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
