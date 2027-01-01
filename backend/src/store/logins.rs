use super::Store;
use crate::api::logins;
use anyhow::Context;
use secrecy::{ExposeSecret, SecretString};
use sqlx::{FromRow, types::Json};
use time::OffsetDateTime;
use url::Url;

#[derive(Clone)]
pub struct Login {
    pub id: i64,
    pub label: String,
    pub url: Url,
    pub credential: Credential,
    pub tools_read: bool,
}

#[derive(Clone)]
pub enum Credential {
    Open,
    Key { key: SecretString },
}

pub struct NewLogin {
    pub label: String,
    pub url: Url,
    pub credential: Credential,
    pub profiles: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum NotAdded {
    NameTaken,
    ProfileGone,
}

#[derive(FromRow)]
pub(super) struct LoginRow {
    id: i64,
    pub(super) label: String,
    url: String,
    url_encrypted: Option<Vec<u8>>,
    key_encrypted: Vec<u8>,
    tools_read: bool,
}

impl Store {
    pub async fn add_login(&self, new: &NewLogin) -> anyhow::Result<Result<i64, NotAdded>> {
        let key = match &new.credential {
            Credential::Open => "",
            Credential::Key { key } => key.expose_secret(),
        };
        let mut change = self.pool.begin().await?;
        let id: Option<i64> = sqlx::query_scalar(
            "insert into logins (label, url, key_encrypted) values ($1, $2, '')
             on conflict (label) do nothing returning id",
        )
        .bind(&new.label)
        .bind(new.url.origin().ascii_serialization())
        .fetch_optional(&mut *change)
        .await?;
        let Some(id) = id else {
            return Ok(Err(NotAdded::NameTaken));
        };
        sqlx::query("update logins set url_encrypted = $2, key_encrypted = $3 where id = $1")
            .bind(id)
            .bind(self.encrypt_for(id, new.url.as_str())?)
            .bind(self.encrypt_for(id, key)?)
            .execute(&mut *change)
            .await?;
        for profile in &new.profiles {
            let is_there = Self::can_hold(profile)
                && sqlx::query_scalar("select exists (select from profiles where id = $1)")
                    .bind(profile)
                    .fetch_one(&mut *change)
                    .await?;
            if !is_there {
                return Ok(Err(NotAdded::ProfileGone));
            }
            self.put_in_profile(&mut change, profile, id).await?;
        }
        change.commit().await?;
        Ok(Ok(id))
    }

    pub async fn logins(&self, profile: &str) -> anyhow::Result<Vec<Login>> {
        let rows: Vec<LoginRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted,
                    tools_read_at is not null as tools_read
             from logins join profile_logins on login_id = id
             where profile_id = $1 order by label",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|row| self.login(row)).collect()
    }

    pub async fn logins_not_listed_between(
        &self,
        profile: Option<&str>,
        start: OffsetDateTime,
        end: OffsetDateTime,
    ) -> anyhow::Result<Vec<Login>> {
        let rows: Vec<LoginRow> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted,
                    tools_read_at is not null as tools_read
             from logins
             where (tools_read_at between $2 and $3) is not true
               and ($1 is null or id in (select login_id from profile_logins where profile_id = $1))",
        )
        .bind(profile)
        .bind(start)
        .bind(end)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|row| self.login(row)).collect()
    }

    pub async fn all_logins(&self) -> anyhow::Result<Vec<logins::Login>> {
        let rows: Vec<(i64, String, String, Vec<Json<logins::Tool>>)> = sqlx::query_as(
            "select id, label, url,
               array(select jsonb_build_object(
                       'name', name,
                       'description', coalesce(definition ->> 'description', ''),
                       'effect', effect)
                     from tools where login_id = id and listed order by name)
             from logins order by label",
        )
        .fetch_all(&self.pool)
        .await?;
        let logins = rows
            .into_iter()
            .map(|(id, name, url, tools)| logins::Login {
                id,
                name,
                server: origin(&url),
                tools: tools.into_iter().map(|Json(tool)| tool).collect(),
            });
        Ok(logins.collect())
    }

    fn open_part(&self, id: i64, label: &str, stored: &[u8]) -> anyhow::Result<SecretString> {
        self.decrypt_for(id, stored)
            .with_context(|| format!("the key of the login {label:?} can't be used"))
    }

    pub(super) fn login(&self, row: LoginRow) -> anyhow::Result<Login> {
        let url = match &row.url_encrypted {
            Some(url) => self.open_part(row.id, &row.label, url)?,
            None => row.url.into(),
        };
        let key = self.open_part(row.id, &row.label, &row.key_encrypted)?;
        let credential = if key.expose_secret().is_empty() {
            Credential::Open
        } else {
            Credential::Key { key }
        };
        Ok(Login {
            id: row.id,
            url: Url::parse(url.expose_secret()).with_context(|| {
                format!("the address of the login {:?} can't be used", row.label)
            })?,
            credential,
            label: row.label,
            tools_read: row.tools_read,
        })
    }
}

fn origin(url: &str) -> String {
    Url::parse(url).map_or_else(|_| String::new(), |url| url.origin().ascii_serialization())
}
