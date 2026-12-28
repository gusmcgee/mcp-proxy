//! The dashboard's password and its sessions. Codes and cookies are stored as hashes.

use super::{Store, hash};
use time::OffsetDateTime;

impl Store {
    /// Makes this the only code that sets the password. Returns false if there's a password already.
    pub async fn offer_code(&self, code: &str) -> anyhow::Result<bool> {
        let offered = sqlx::query("update dashboard set code = $1 where password is null")
            .bind(hash(code))
            .execute(&self.pool)
            .await?;
        Ok(offered.rows_affected() == 1)
    }

    /// Takes the password and every session away, and makes this the code that sets a new one.
    pub async fn reset_password(&self, code: &str) -> anyhow::Result<()> {
        let mut transaction = self.pool.begin().await?;
        // This waits for anyone who is just signing in, so their session is deleted too.
        sqlx::query("update dashboard set code = $1, password = null")
            .bind(hash(code))
            .execute(&mut *transaction)
            .await?;
        sqlx::query("delete from sessions")
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Whether this code would set the password now.
    pub async fn code_works(&self, code: &str) -> anyhow::Result<bool> {
        let works = sqlx::query_scalar("select exists (select from dashboard where code = $1)")
            .bind(hash(code))
            .fetch_one(&self.pool)
            .await?;
        Ok(works)
    }

    /// Uses up the code to set the password, and starts a session. Returns false if the code doesn't work.
    ///
    /// It's one statement, so of two at once only one finds the code.
    pub async fn set_password(
        &self,
        code: &str,
        password: &str,
        session: &str,
        now: OffsetDateTime,
    ) -> anyhow::Result<bool> {
        let done = sqlx::query(
            "with done as (
               update dashboard set code = null, password = $2 where code = $1 returning 1
             )
             insert into sessions (hash, last_used_at) select $3, $4 from done",
        )
        .bind(hash(code))
        .bind(password)
        .bind(hash(session))
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    /// The password's hash, if one is set.
    pub async fn password(&self) -> anyhow::Result<Option<String>> {
        let password = sqlx::query_scalar("select password from dashboard")
            .fetch_one(&self.pool)
            .await?;
        Ok(password)
    }

    /// Starts a session. Returns false if the password isn't this one any more, because someone has just reset it.
    pub async fn add_session(
        &self,
        password: &str,
        session: &str,
        now: OffsetDateTime,
    ) -> anyhow::Result<bool> {
        let added = sqlx::query(
            "insert into sessions (hash, last_used_at)
             select $2, $3 from dashboard where password = $1 for share",
        )
        .bind(password)
        .bind(hash(session))
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(added.rows_affected() == 1)
    }

    /// Whether there's a session with this cookie that was last used after `oldest`. That counts as a use.
    pub async fn use_session(
        &self,
        session: &str,
        oldest: OffsetDateTime,
        now: OffsetDateTime,
    ) -> anyhow::Result<bool> {
        let used = sqlx::query(
            "update sessions set last_used_at = $3 where hash = $1 and last_used_at > $2",
        )
        .bind(hash(session))
        .bind(oldest)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(used.rows_affected() == 1)
    }

    pub async fn end_session(&self, session: &str) -> anyhow::Result<()> {
        sqlx::query("delete from sessions where hash = $1")
            .bind(hash(session))
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Deletes the sessions that weren't used after `oldest`.
    pub async fn delete_old_sessions(&self, oldest: OffsetDateTime) -> anyhow::Result<()> {
        sqlx::query("delete from sessions where last_used_at <= $1")
            .bind(oldest)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
