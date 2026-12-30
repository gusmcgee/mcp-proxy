//! Logins, each with its own key.

use super::Store;
use anyhow::Context;
use secrecy::{ExposeSecret, SecretString};
use sqlx::FromRow;
use url::Url;

/// One account on a server.
pub struct Login {
    pub id: i64,
    pub label: String,
    /// The whole address. It can hold a key, so it isn't shown or logged.
    pub url: String,
    /// None if its server needs no sign-in.
    pub key: Option<SecretString>,
    /// Whether the names of its tools have ever been saved.
    pub tools_read: bool,
}

/// A login as Postgres holds it.
#[derive(FromRow)]
pub(super) struct Row {
    id: i64,
    label: String,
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
        // The key is encrypted for this one id, so the row has to exist first.
        let id = sqlx::query_scalar(
            "insert into logins (label, url, key_encrypted) values ($1, $2, '') returning id",
        )
        .bind(label)
        .bind(url)
        .fetch_one(&mut *transaction)
        .await?;
        sqlx::query("update logins set key_encrypted = $2 where id = $1")
            .bind(id)
            .bind(self.encrypt(id, key.expose_secret())?)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(id)
    }

    /// The logins of a profile, by label.
    pub async fn logins(&self, profile: &str) -> anyhow::Result<Vec<Login>> {
        let rows: Vec<Row> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, tools_read
             from logins join profile_logins on login_id = id
             where profile_id = $1 order by label",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|row| self.login(row)).collect()
    }

    pub(super) fn login(&self, row: Row) -> anyhow::Result<Login> {
        let open = |stored: Vec<u8>| {
            self.decrypt(row.id, &stored)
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

/// The part of an address that is shown. What comes after the port can hold a key, and so can a user name.
pub(super) fn origin(url: &str) -> String {
    Url::parse(url).map_or_else(|_| String::new(), |url| url.origin().ascii_serialization())
}
