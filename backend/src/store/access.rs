//! The access that apps got by signing in.

use super::{Store, hash};
use crate::{access::Request, api::apps::ConnectedApp, clock};
use time::Duration;

/// How long an app has to come for its access after the approval.
const CODE_LASTS: Duration = Duration::minutes(1);
/// An access that nobody renewed for so long ends.
const UNUSED: Duration = Duration::days(90);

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
