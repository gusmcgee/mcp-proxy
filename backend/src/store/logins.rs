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
    pub url: String,
    pub key: Option<SecretString>,
    pub tools_read: bool,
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
    pub async fn add_login(
        &self,
        label: &str,
        url: &str,
        key: &SecretString,
    ) -> anyhow::Result<i64> {
        let mut transaction = self.pool.begin().await?;
        let id = sqlx::query_scalar(
            "insert into logins (label, url, key_encrypted) values ($1, $2, '') returning id",
        )
        .bind(label)
        .bind(url)
        .fetch_one(&mut *transaction)
        .await?;
        sqlx::query("update logins set key_encrypted = $2 where id = $1")
            .bind(id)
            .bind(self.encrypt_for(id, key.expose_secret())?)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(id)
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

    pub(super) fn login(&self, row: LoginRow) -> anyhow::Result<Login> {
        let open = |stored: Vec<u8>| {
            self.decrypt_for(row.id, &stored)
                .with_context(|| format!("the key of the login {:?} can't be used", row.label))
        };
        let url = row.url_encrypted.map(open).transpose()?;
        let key = open(row.key_encrypted)?;
        Ok(Login {
            id: row.id,
            url: url.map_or(row.url, |url| url.expose_secret().to_owned()),
            key: (!key.expose_secret().is_empty()).then_some(key),
            label: row.label,
            tools_read: row.tools_read,
        })
    }
}

pub(super) fn origin(url: &str) -> String {
    Url::parse(url).map_or_else(|_| String::new(), |url| url.origin().ascii_serialization())
}
