use super::{Store, hash};
use crate::{
    access::{Request, Tokens},
    api::apps::ConnectedApp,
    clock,
};
use sqlx::FromRow;
use time::{Duration, OffsetDateTime};

const CODE_LASTS: Duration = Duration::minutes(1);
pub(crate) const TOKEN_LASTS: Duration = Duration::hours(1);
const UNUSED_ACCESS_LASTS: Duration = Duration::days(90);
const REPEATS_LAST_AFTER_FIRST_USE: Duration = Duration::minutes(1);

#[derive(FromRow)]
struct Renewable {
    id: i64,
    renewal_hash: Vec<u8>,
    used_renewal_hash: Option<Vec<u8>>,
    salt: Option<Vec<u8>>,
}

#[derive(FromRow)]
struct OpenedAccess {
    id: i64,
    last_used_at: Option<OffsetDateTime>,
    first_used_at: Option<OffsetDateTime>,
}

impl Store {
    pub(crate) async fn approve(
        &self,
        request: &Request,
        name: &str,
        code: &str,
    ) -> anyhow::Result<bool> {
        let now = clock::now();
        let mut transaction = self.pool.begin().await?;
        sqlx::query("select from profiles where id = $1 for no key update")
            .bind(&request.profile.id)
            .execute(&mut *transaction)
            .await?;
        let added = sqlx::query(
            "insert into app_access (app_id, name, profile_id, connected_at, ends_at, code_hash, returns_to, challenge)
             select $1, $2, $3, $4, $5, $6, $7, $8
             where not exists (select from app_access where profile_id = $3 and name = $2 and ends_at > $4)
             on conflict (challenge) do nothing",
        )
        .bind(&request.app_id)
        .bind(name)
        .bind(&request.profile.id)
        .bind(now)
        .bind(now + CODE_LASTS)
        .bind(hash(code))
        .bind(&request.returns_to)
        .bind(&request.challenge)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(added.rows_affected() == 1)
    }

    pub(crate) async fn was_approved(&self, challenge: &str) -> anyhow::Result<bool> {
        let found =
            sqlx::query_scalar("select exists (select from app_access where challenge = $1)")
                .bind(challenge)
                .fetch_one(&self.pool)
                .await?;
        Ok(found)
    }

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
        .bind(now + UNUSED_ACCESS_LASTS)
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

    pub(crate) async fn renew(
        &self,
        renewal: &str,
        app_id: &str,
        profile: Option<&str>,
        new_salt: &[u8],
    ) -> anyhow::Result<Option<Tokens>> {
        let Some(family) = Tokens::family_of(renewal) else {
            return Ok(None);
        };
        let now = clock::now();
        let mut transaction = self.pool.begin().await?;
        let access: Option<Renewable> = sqlx::query_as(
            "select id, renewal_hash, used_renewal_hash, salt from app_access
             where family_hash = $1 and app_id = $2 and profile_id = coalesce($3, profile_id) and ends_at > $4
             for update",
        )
        .bind(hash(family))
        .bind(app_id)
        .bind(profile)
        .bind(now)
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(access) = access else {
            return Ok(None);
        };
        let used = hash(renewal);
        if used == access.renewal_hash {
            let tokens = Tokens::after(family, renewal, new_salt);
            sqlx::query(
                "update app_access
                 set renewal_hash = $2, used_renewal_hash = $3, salt = $4, ends_at = $5
                 where id = $1",
            )
            .bind(access.id)
            .bind(hash(&tokens.renewal))
            .bind(used)
            .bind(new_salt)
            .bind(now + UNUSED_ACCESS_LASTS)
            .execute(&mut *transaction)
            .await?;
            sqlx::query("insert into app_tokens (hash, access_id, ends_at) values ($1, $2, $3)")
                .bind(hash(&tokens.access))
                .bind(access.id)
                .bind(now + TOKEN_LASTS)
                .execute(&mut *transaction)
                .await?;
            transaction.commit().await?;
            return Ok(Some(tokens));
        }
        if let Some(last_salt) = access.salt
            && access.used_renewal_hash == Some(used)
        {
            let tokens = Tokens::after(family, renewal, &last_salt);
            let repeated = sqlx::query(
                "update app_tokens set ends_at = $2
                 where hash = $1 and (first_used_at is null or first_used_at > $3)",
            )
            .bind(hash(&tokens.access))
            .bind(now + TOKEN_LASTS)
            .bind(now - REPEATS_LAST_AFTER_FIRST_USE)
            .execute(&mut *transaction)
            .await?;
            if repeated.rows_affected() == 1 {
                sqlx::query("update app_access set ends_at = $2 where id = $1")
                    .bind(access.id)
                    .bind(now + UNUSED_ACCESS_LASTS)
                    .execute(&mut *transaction)
                    .await?;
                transaction.commit().await?;
                return Ok(Some(tokens));
            }
        }
        sqlx::query("delete from app_access where id = $1")
            .bind(access.id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(None)
    }

    pub(crate) async fn verify(
        &self,
        profile: &str,
        token: &str,
    ) -> anyhow::Result<Option<String>> {
        if !Self::can_hold(profile) {
            return Ok(None);
        }
        let now = clock::now();
        let found: Option<OpenedAccess> = sqlx::query_as(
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
        if found.first_used_at.is_none() {
            sqlx::query(
                "update app_tokens set first_used_at = $2 where hash = $1 and first_used_at is null",
            )
            .bind(hash(token))
            .bind(now)
            .execute(&self.pool)
            .await?;
        }
        let noted_this_minute = found
            .last_used_at
            .is_some_and(|it| now - it <= Duration::minutes(1));
        if !noted_this_minute {
            sqlx::query("update app_access set last_used_at = $2 where id = $1")
                .bind(found.id)
                .bind(now)
                .execute(&self.pool)
                .await?;
        }
        Ok(Some(found.id.to_string()))
    }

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

    pub(crate) async fn revoke(&self, token: &str, app_id: Option<&str>) -> anyhow::Result<()> {
        sqlx::query(
            "delete from app_access
             where (renewal_hash = $1 or used_renewal_hash = $1
                    or id = (select access_id from app_tokens where hash = $1))
               and app_id = coalesce($2, app_id)",
        )
        .bind(hash(token))
        .bind(app_id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(crate) async fn tidy_access(&self) -> anyhow::Result<()> {
        let now = clock::now();
        for (expired, before) in [
            ("delete from app_access where ends_at <= $1", now),
            (
                "delete from app_tokens where ends_at <= $1",
                now - UNUSED_ACCESS_LASTS,
            ),
        ] {
            sqlx::query(expired)
                .bind(before)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }
}
