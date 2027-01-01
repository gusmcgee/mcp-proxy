use super::{Store, logins::origin};
use anyhow::Context;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, PgTransaction, types::Json};
use utoipa::ToSchema;

type ServerName = String;
type Origin = String;

pub struct Profile {
    pub id: String,
    pub name: String,
    pub servers: Vec<(ServerName, Origin)>,
    pub logins: Vec<LoginInProfile>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct LoginInProfile {
    pub login: i64,
    pub tools_on: Vec<String>,
}

#[derive(FromRow)]
struct ProfileRow {
    id: String,
    shown: String,
    labels: Vec<String>,
    urls: Vec<String>,
    logins: Vec<Json<LoginInProfile>>,
}

#[derive(Debug, PartialEq)]
pub enum NotMade {
    NameTaken,
    LoginGone,
}

impl Store {
    pub fn is_label(name: &str) -> bool {
        let allowed = |it: u8| matches!(it, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-');
        (1..=16).contains(&name.len()) && name.bytes().all(allowed) && !name.contains("__")
    }

    pub async fn make_profile(
        &self,
        name: &str,
        logins: &[i64],
    ) -> anyhow::Result<Result<Profile, NotMade>> {
        let id = unguessable_id()?;
        let mut change = self.pool.begin().await?;
        let added = sqlx::query(
            "insert into profiles (id, name) values ($1, $2) on conflict (name) do nothing",
        )
        .bind(&id)
        .bind(name)
        .execute(&mut *change)
        .await?;
        if added.rows_affected() == 0 {
            return Ok(Err(NotMade::NameTaken));
        }
        if !self.put_all_in_profile(&mut change, &id, logins).await? {
            return Ok(Err(NotMade::LoginGone));
        }
        change.commit().await?;
        let made = self.profile(&id).await?;
        Ok(Ok(made.context("the new profile is gone again")?))
    }

    pub async fn set_logins(&self, profile: &str, logins: &[i64]) -> anyhow::Result<bool> {
        if !Self::can_hold(profile) {
            return Ok(false);
        }
        let mut change = self.pool.begin().await?;
        let found = sqlx::query("select from profiles where id = $1 for update")
            .bind(profile)
            .execute(&mut *change)
            .await?;
        if found.rows_affected() == 0
            || !self
                .put_all_in_profile(&mut change, profile, logins)
                .await?
        {
            return Ok(false);
        }
        sqlx::query("delete from profile_logins where profile_id = $1 and login_id <> all($2)")
            .bind(profile)
            .bind(logins)
            .execute(&mut *change)
            .await?;
        change.commit().await?;
        Ok(true)
    }

    async fn put_all_in_profile(
        &self,
        change: &mut PgTransaction<'_>,
        profile: &str,
        logins: &[i64],
    ) -> anyhow::Result<bool> {
        let locked_in_the_same_order_everywhere: Vec<i64> = sqlx::query_scalar(
            "select id from logins
             where id = any($2)
               or id in (select login_id from profile_logins where profile_id = $1)
             order by id for update",
        )
        .bind(profile)
        .bind(logins)
        .fetch_all(&mut **change)
        .await?;
        let all_there = logins
            .iter()
            .all(|login| locked_in_the_same_order_everywhere.contains(login));
        if all_there {
            for login in logins {
                self.put_in_profile(change, profile, *login).await?;
            }
        }
        Ok(all_there)
    }

    pub async fn profiles(&self) -> anyhow::Result<Vec<Profile>> {
        self.read_profiles(None).await
    }

    pub async fn profile(&self, id: &str) -> anyhow::Result<Option<Profile>> {
        if !Self::can_hold(id) {
            return Ok(None);
        }
        Ok(self.read_profiles(Some(id)).await?.pop())
    }

    async fn read_profiles(&self, only: Option<&str>) -> anyhow::Result<Vec<Profile>> {
        let rows: Vec<ProfileRow> = sqlx::query_as(
            "select id, coalesce(name, id) as shown,
               array(select label from profile_logins join logins on logins.id = login_id
                     where profile_id = profiles.id order by label) as labels,
               array(select url from profile_logins join logins on logins.id = login_id
                     where profile_id = profiles.id order by label) as urls,
               array(select jsonb_build_object(
                       'login', login_id,
                       'tools_on', array(
                         select tool from tool_switches
                         join tools on tools.login_id = tool_switches.login_id and tools.name = tool
                         where profile_id = profiles.id and tool_switches.login_id = logins.id
                           and listed order by tool))
                     from profile_logins join logins on logins.id = login_id
                     where profile_id = profiles.id order by label) as logins
             from profiles where $1 is null or id = $1 order by shown",
        )
        .bind(only)
        .fetch_all(&self.pool)
        .await?;
        let profiles = rows.into_iter().map(|row| Profile {
            id: row.id,
            name: row.shown,
            servers: row
                .labels
                .into_iter()
                .zip(row.urls.iter().map(|url| origin(url)))
                .collect(),
            logins: row.logins.into_iter().map(|Json(login)| login).collect(),
        });
        Ok(profiles.collect())
    }

    pub async fn add_server(
        &self,
        profile: &str,
        name: &str,
        url: &str,
    ) -> anyhow::Result<Option<i64>> {
        let mut transaction = self.pool.begin().await?;
        let login: Option<i64> = sqlx::query_scalar(
            "insert into logins (label, url, key_encrypted) values ($1, $2, '')
             on conflict (label) do nothing returning id",
        )
        .bind(name)
        .bind(origin(url))
        .fetch_optional(&mut *transaction)
        .await?;
        let Some(login) = login else {
            return Ok(None);
        };
        sqlx::query("update logins set url_encrypted = $2, key_encrypted = $3 where id = $1")
            .bind(login)
            .bind(self.encrypt_for(login, url)?)
            .bind(self.encrypt_for(login, "")?)
            .execute(&mut *transaction)
            .await?;
        self.put_in_profile(&mut transaction, profile, login)
            .await?;
        transaction.commit().await?;
        Ok(Some(login))
    }
}

fn unguessable_id() -> anyhow::Result<String> {
    let characters = ('0'..='9').chain('A'..='Z').chain('a'..='z');
    let characters: Vec<_> = characters.collect();
    let random = || {
        let number = getrandom::u64().context("the system gives no random numbers")?;
        Ok(characters[(number % characters.len() as u64) as usize])
    };
    std::iter::repeat_with(random).take(22).collect()
}
