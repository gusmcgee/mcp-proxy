use super::{Store, hash};
use time::OffsetDateTime;

impl Store {
    pub async fn offer_code(&self, code: &str) -> anyhow::Result<bool> {
        let offered = sqlx::query("update dashboard set code = $1 where password is null")
            .bind(hash(code))
            .execute(&self.pool)
            .await?;
        Ok(offered.rows_affected() == 1)
    }

    pub async fn reset_password(&self, code: &str) -> anyhow::Result<()> {
        let mut transaction = self.pool.begin().await?;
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

    pub async fn code_works(&self, code: &str) -> anyhow::Result<bool> {
        let works = sqlx::query_scalar("select exists (select from dashboard where code = $1)")
            .bind(hash(code))
            .fetch_one(&self.pool)
            .await?;
        Ok(works)
    }

    pub async fn set_password(
        &self,
        code: &str,
        password_hash: &str,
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
        .bind(password_hash)
        .bind(hash(session))
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(done.rows_affected() == 1)
    }

    pub async fn password(&self) -> anyhow::Result<Option<String>> {
        let password_hash = sqlx::query_scalar("select password from dashboard")
            .fetch_one(&self.pool)
            .await?;
        Ok(password_hash)
    }

    pub async fn add_session(
        &self,
        password_hash: &str,
        session: &str,
        now: OffsetDateTime,
    ) -> anyhow::Result<bool> {
        let added = sqlx::query(
            "insert into sessions (hash, last_used_at)
             select $2, $3 from dashboard where password = $1 for share",
        )
        .bind(password_hash)
        .bind(hash(session))
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(added.rows_affected() == 1)
    }

    pub async fn use_session(
        &self,
        session: &str,
        used_after: OffsetDateTime,
        now: OffsetDateTime,
    ) -> anyhow::Result<bool> {
        let used = sqlx::query(
            "update sessions set last_used_at = $3 where hash = $1 and last_used_at > $2",
        )
        .bind(hash(session))
        .bind(used_after)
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

    pub async fn delete_old_sessions(&self, unused_since: OffsetDateTime) -> anyhow::Result<()> {
        sqlx::query("delete from sessions where last_used_at <= $1")
            .bind(unused_since)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
