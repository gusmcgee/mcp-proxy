use super::Store;
use crate::{
    calls::{NewCall, Outcome, OutcomeWord, Reason},
    clock,
};
use ::time::{OffsetDateTime, serde::rfc3339};
use serde::Serialize;
use sqlx::FromRow;
use std::time::Duration;
use utoipa::ToSchema;

const CALLS_ARE_KEPT: time::Duration = time::Duration::days(7);

#[derive(FromRow, Serialize, ToSchema)]
pub struct SavedCall {
    id: i64,
    #[serde(with = "rfc3339")]
    began_at: OffsetDateTime,
    #[schema(required)]
    took_ms: Option<i64>,
    #[schema(required)]
    login_id: Option<i64>,
    login: String,
    profile: String,
    app: String,
    tool: String,
    outcome: OutcomeWord,
    #[schema(required)]
    reason: Option<Reason>,
}

#[derive(FromRow, Serialize, ToSchema)]
pub struct News {
    #[serde(with = "rfc3339::option")]
    #[schema(required)]
    pub newest_end: Option<OffsetDateTime>,
    problems: i64,
}

impl Store {
    pub(crate) async fn ended_calls(
        &self,
        only_problems: bool,
        before: Option<i64>,
        most: usize,
    ) -> anyhow::Result<Vec<SavedCall>> {
        let calls = sqlx::query_as(
            "select id, began_at, took_ms, login_id, login, profile, app, tool, outcome, reason
             from calls
             where outcome is not null and ($2 is null or id < $2)
               and (not $1 or outcome in ('not_done', 'not_known'))
             order by id desc limit $3",
        )
        .bind(only_problems)
        .bind(before)
        .bind(i64::try_from(most)?)
        .fetch_all(&self.pool)
        .await?;
        Ok(calls)
    }

    pub(crate) async fn news_of_calls(
        &self,
        since: Option<OffsetDateTime>,
    ) -> anyhow::Result<News> {
        let news = sqlx::query_as(
            "select max(ended_at) as newest_end,
                    count(*) filter (where outcome in ('not_done', 'not_known')
                                     and ($1 is null or ended_at > $1)) as problems
             from calls",
        )
        .bind(since)
        .fetch_one(&self.pool)
        .await?;
        Ok(news)
    }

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
        sqlx::query("update calls set took_ms = $2, outcome = $3, reason = $4, ended_at = now() where id = $1")
            .bind(id)
            .bind(i64::try_from(took.as_millis())?)
            .bind(outcome.word())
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
        sqlx::query(
            "update calls set outcome = $1, reason = $2, ended_at = now() where outcome is null",
        )
        .bind(outcome.word())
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
