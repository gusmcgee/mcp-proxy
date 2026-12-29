//! The access that apps got by signing in.

use super::{Store, hash};
use crate::{
    access::{Request, Tokens},
    api::apps::ConnectedApp,
    clock,
};
use sqlx::FromRow;
use time::{Duration, OffsetDateTime};

/// How long an app has to come for its access after the approval.
const CODE_LASTS: Duration = Duration::minutes(1);
/// How long a token opens its profile.
pub(crate) const TOKEN_LASTS: Duration = Duration::hours(1);
/// An access that nobody renewed for so long ends.
const UNUSED: Duration = Duration::days(90);

/// What a token opens.
#[derive(FromRow)]
struct Found {
    id: i64,
    last_used_at: Option<OffsetDateTime>,
    first_used_at: Option<OffsetDateTime>,
}

impl Store {
    /// Saves an approval, unless this request has one already.
    pub(crate) async fn approve(&self, request: &Request, code: &str) -> anyhow::Result<bool> {
        let now = clock::now();
        let added = sqlx::query(
            "insert into app_access (app_id, name, profile_id, connected_at, ends_at, code_hash, returns_to, challenge)
             values ($1, $2, $3, $4, $5, $6, $7, $8) on conflict (challenge) do nothing",
        )
        .bind(&request.app_id)
        .bind(&request.app)
        .bind(&request.profile.id)
        .bind(now)
        .bind(now + CODE_LASTS)
        .bind(hash(code))
        .bind(&request.returns_to)
        .bind(&request.challenge)
        .execute(&self.pool)
        .await?;
        Ok(added.rows_affected() == 1)
    }

    /// Whether the request with this challenge was approved already. Each request has its own.
    pub(crate) async fn was_approved(&self, challenge: &str) -> anyhow::Result<bool> {
        let found =
            sqlx::query_scalar("select exists (select from app_access where challenge = $1)")
                .bind(challenge)
                .fetch_one(&self.pool)
                .await?;
        Ok(found)
    }

    /// Swaps a code for these tokens, if everything is as in the approval. What the app leaves out isn't compared.
    pub(crate) async fn swap(
        &self,
        code: &str,
        app_id: &str,
        returns_to: Option<&str>,
        challenge: &str,
        profile: Option<&str>,
        tokens: &Tokens,
    ) -> anyhow::Result<bool> {
        let now = clock::now();
        // One statement, so of several swaps at once only the first finds the row without tokens.
        let swapped = sqlx::query(
            "with swapped as (
               update app_access set ends_at = $6, family_hash = $7, renewal_hash = $8
               where code_hash = $1 and app_id = $2 and returns_to = coalesce($3, returns_to) and challenge = $4
                 and profile_id = coalesce($5, profile_id) and family_hash is null and ends_at > $9
               returning id
             )
             insert into app_tokens (hash, access_id, ends_at) select $10, id, $11 from swapped",
        )
        .bind(hash(code))
        .bind(app_id)
        .bind(returns_to)
        .bind(challenge)
        .bind(profile)
        .bind(now + UNUSED)
        .bind(hash(tokens.family()))
        .bind(hash(&tokens.renewal))
        .bind(now)
        .bind(hash(&tokens.access))
        .bind(now + TOKEN_LASTS)
        .execute(&self.pool)
        .await?;
        if swapped.rows_affected() == 1 {
            return Ok(true);
        }
        // Whoever uses a code again may have stolen it, or the first one did. So nobody keeps what it gave.
        // With anything wrong it proves nothing, because the code alone is in the browser's history.
        sqlx::query(
            "delete from app_access
             where code_hash = $1 and app_id = $2 and returns_to = coalesce($3, returns_to) and challenge = $4
               and profile_id = coalesce($5, profile_id) and family_hash is not null",
        )
            .bind(hash(code))
            .bind(app_id)
            .bind(returns_to)
            .bind(challenge)
            .bind(profile)
            .execute(&self.pool)
            .await?;
        Ok(false)
    }

    /// The ID of the access with this token, if it opens this profile now.
    pub(crate) async fn verify(
        &self,
        profile: &str,
        token: &str,
    ) -> anyhow::Result<Option<String>> {
        if !Self::can_hold(profile) {
            return Ok(None);
        }
        let now = clock::now();
        let found: Option<Found> = sqlx::query_as(
            "select id, last_used_at, first_used_at from app_access join app_tokens on access_id = id
             where hash = $1 and profile_id = $2 and app_tokens.ends_at > $3",
        )
        .bind(hash(token))
        .bind(profile)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;
        let Some(found) = found else {
            return Ok(None);
        };
        // Two statements, because one would lock the rows in another order than a renewal does.
        if found.first_used_at.is_none() {
            sqlx::query(
                "update app_tokens set first_used_at = $2 where hash = $1 and first_used_at is null",
            )
            .bind(hash(token))
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        // An app can make hundreds of calls at once. Only one a minute is written down.
        if found
            .last_used_at
            .is_none_or(|it| now - it > Duration::minutes(1))
        {
            sqlx::query("update app_access set last_used_at = $2 where id = $1")
                .bind(found.id)
                .bind(now)
                .execute(&self.pool)
                .await?;
        }
        Ok(Some(found.id.to_string()))
    }

    /// The apps whose access to this profile works now, and the ones that were approved and haven't come for it yet.
    pub(crate) async fn connected(&self, profile: &str) -> anyhow::Result<Vec<ConnectedApp>> {
        let apps = sqlx::query_as(
            "select id::text, name, connected_at, last_used_at from app_access
             where profile_id = $1 and ends_at > $2 order by app_access.id",
        )
        .bind(profile)
        .bind(clock::now())
        .fetch_all(&self.pool)
        .await?;
        Ok(apps)
    }

    pub(crate) async fn remove_access(&self, id: i64) -> anyhow::Result<()> {
        sqlx::query("delete from app_access where id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub(crate) async fn tidy_access(&self) -> anyhow::Result<()> {
        let now = clock::now();
        // Tokens stay as long as their renewal, which needs to know whether they were used.
        for (expired, before) in [
            ("delete from app_access where ends_at <= $1", now),
            ("delete from app_tokens where ends_at <= $1", now - UNUSED),
        ] {
            sqlx::query(expired)
                .bind(before)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }
}
