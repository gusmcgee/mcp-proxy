use super::Store;
use crate::{
    calls::{NewCall, Outcome, Reason},
    clock,
};
use std::time::Duration;

const CALLS_ARE_KEPT: time::Duration = time::Duration::days(7);

impl Store {
    pub(crate) async fn save_call(&self, call: &NewCall) -> anyhow::Result<i64> {
        let id = sqlx::query_scalar(
            "insert into calls (began_at, login_id, login, profile, app, tool)
             select $1, (select id from logins where id = $2 for key share), $3,
                    coalesce((select name from profiles where id = $4), $4),
                    coalesce((select name from app_access where id::text = $5), 'Unknown app'), $6
             returning id",
        )
        .bind(call.began_at)
        .bind(call.login_id)
        .bind(&call.login)
        .bind(&call.profile)
        .bind(&call.caller.0)
        .bind(&call.tool)
        .fetch_one(&self.pool)
        .await?;
        Ok(id)
    }

    pub(crate) async fn save_end_of_call(
        &self,
        id: i64,
        took: Duration,
        outcome: Outcome,
    ) -> anyhow::Result<()> {
        sqlx::query("update calls set took_ms = $2, outcome = $3, reason = $4 where id = $1")
            .bind(id)
            .bind(i64::try_from(took.as_millis())?)
            .bind(outcome.name())
            .bind(outcome.reason())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn forget_calls(&self, ids: &[i64]) -> anyhow::Result<()> {
        sqlx::query("delete from calls where id = any($1)")
            .bind(ids)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn end_calls_of_the_last_run(&self) -> anyhow::Result<()> {
        let outcome = Outcome::NotKnown(Reason::AppEnded);
        sqlx::query("update calls set outcome = $1, reason = $2 where outcome is null")
            .bind(outcome.name())
            .bind(outcome.reason())
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn delete_old_calls(&self) -> anyhow::Result<()> {
        sqlx::query("delete from calls where began_at <= $1")
            .bind(clock::now() - CALLS_ARE_KEPT)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}
