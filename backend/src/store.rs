//! Everything that is kept in Postgres. Here are logins, their tools, and profiles.

mod dashboard;

mod app_sessions;
mod profiles;

use crate::settings::Settings;
use anyhow::{Context, anyhow, ensure};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Generate, Payload},
};
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, postgres::PgPoolOptions};
use std::{collections::BTreeSet, time::Duration};
use url::Url;

pub use profiles::Profile;

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
    cipher: XChaCha20Poly1305,
}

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

/// A login as Postgres holds it: id, label, url_encrypted, key_encrypted and tools_read.
type Row = (i64, String, Vec<u8>, Stored, bool);

/// An encrypted key, if there is one.
type Stored = Option<Vec<u8>>;

impl Store {
    /// Connects, and brings the tables up to date.
    pub async fn open(settings: &Settings) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
            // An app shouldn't wait long to hear that the database is down.
            .acquire_timeout(Duration::from_secs(5))
            .connect(settings.database_url.expose_secret())
            .await
            .context("the database can't be reached")?;
        sqlx::migrate!()
            .run(&pool)
            .await
            .context("the database can't be brought up to date")?;
        let cipher = XChaCha20Poly1305::new(settings.key.expose_secret().into());
        let store = Self { pool, cipher };
        store.encrypt_old_urls().await?;
        Ok(store)
    }

    /// Encrypts the addresses that were stored before `url_encrypted` was there.
    async fn encrypt_old_urls(&self) -> anyhow::Result<()> {
        let old: Vec<(i64, String)> =
            sqlx::query_as("select id, url from logins where url_encrypted is null")
                .fetch_all(&self.pool)
                .await?;
        for (id, url) in old {
            sqlx::query("update logins set url = $2, url_encrypted = $3 where id = $1")
                .bind(id)
                .bind(origin(&url))
                .bind(self.encrypt(id, &url)?)
                .execute(&self.pool)
                .await?;
        }
        Ok(())
    }

    /// Fails if the database doesn't answer.
    pub async fn check(&self) -> anyhow::Result<()> {
        sqlx::query("select 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Whether Postgres can store and look up this text. It can't hold a zero, or index more than 2,704 bytes.
    pub fn can_hold(text: &str) -> bool {
        !text.contains('\0') && text.len() <= 1000
    }

    pub async fn add_login(
        &self,
        label: &str,
        url: &str,
        key: &SecretString,
    ) -> anyhow::Result<i64> {
        let mut transaction = self.pool.begin().await?;
        let id = self
            .save_login(&mut transaction, label, url, Some(key))
            .await?
            .context("the name is taken")?;
        transaction.commit().await?;
        Ok(id)
    }

    /// Returns None if the label is taken.
    async fn save_login(
        &self,
        connection: &mut PgConnection,
        label: &str,
        url: &str,
        key: Option<&SecretString>,
    ) -> anyhow::Result<Option<i64>> {
        // Both are encrypted for this one id, so the row has to exist first.
        let id = sqlx::query_scalar(
            "insert into logins (label, url) values ($1, $2)
             on conflict (label) do nothing returning id",
        )
        .bind(label)
        .bind(origin(url))
        .fetch_optional(&mut *connection)
        .await?;
        let Some(id) = id else {
            return Ok(None);
        };
        let key = key.map(|key| self.encrypt(id, key.expose_secret()));
        sqlx::query("update logins set url_encrypted = $2, key_encrypted = $3 where id = $1")
            .bind(id)
            .bind(self.encrypt(id, url)?)
            .bind(key.transpose()?)
            .execute(connection)
            .await?;
        Ok(Some(id))
    }

    /// Adds a profile with these logins, and the key that its app uses.
    pub async fn add_profile(
        &self,
        id: &str,
        labels: &[String],
        app_key: &SecretString,
    ) -> anyhow::Result<()> {
        let mut transaction = self.pool.begin().await?;
        sqlx::query("insert into profiles (id) values ($1)")
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        for label in labels {
            let added = sqlx::query(
                "insert into profile_logins (profile_id, login_id)
                 select $1, id from logins where label = $2",
            )
            .bind(id)
            .bind(label)
            .execute(&mut *transaction)
            .await?;
            ensure!(added.rows_affected() == 1, "no login is called {label:?}");
        }
        sqlx::query("insert into app_keys (hash, profile_id) values ($1, $2)")
            .bind(hash(app_key.expose_secret()))
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Whether this is the key of an app that may use this profile.
    pub async fn opens(&self, profile: &str, app_key: &str) -> anyhow::Result<bool> {
        if !Self::can_hold(profile) {
            return Ok(false);
        }
        let opens = sqlx::query_scalar(
            "select exists (select from app_keys where hash = $1 and profile_id = $2)",
        )
        .bind(hash(app_key))
        .bind(profile)
        .fetch_one(&self.pool)
        .await?;
        Ok(opens)
    }

    /// The logins of a profile, by label.
    pub async fn logins(&self, profile: &str) -> anyhow::Result<Vec<Login>> {
        let rows: Vec<Row> = sqlx::query_as(
            "select id, label, url_encrypted, key_encrypted, tools_read
             from logins join profile_logins on login_id = id
             where profile_id = $1 order by label",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|row| self.login(row)).collect()
    }

    /// Saves the names of all the tools a login has now, in place of the ones it had. Leaves out what it can't hold.
    pub async fn save_tools(&self, login: i64, names: &[String]) -> anyhow::Result<()> {
        let names: BTreeSet<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|name| Self::can_hold(name))
            .collect();
        let (read, stored): (bool, Vec<String>) = sqlx::query_as(
            "select tools_read, array(select name from tools where login_id = id)
             from logins where id = $1",
        )
        .bind(login)
        .fetch_one(&self.pool)
        .await?;
        // Every listing ends up here, and the names rarely change.
        if read && names == stored.iter().map(String::as_str).collect() {
            return Ok(());
        }

        let mut transaction = self.pool.begin().await?;
        // This locks the login's row first, so two lists saved at once can't end up mixed.
        sqlx::query("update logins set tools_read = true where id = $1")
            .bind(login)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("delete from tools where login_id = $1")
            .bind(login)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("insert into tools (login_id, name) select $1, unnest($2::text[])")
            .bind(login)
            .bind(names.into_iter().collect::<Vec<_>>())
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Which login of the profile a call to `name` goes to, and what its server calls that tool.
    ///
    /// Names are compared whole and never split. `a_` with the tool `x` and `a` with the tool `_x` are both `a___x`,
    /// and a name that two logins share belongs to neither.
    pub async fn find(&self, profile: &str, name: &str) -> anyhow::Result<Option<(Login, String)>> {
        if name.contains('\0') {
            return Ok(None);
        }
        let mut rows: Vec<(i64, String, Vec<u8>, Stored, bool, String)> = sqlx::query_as(
            "select id, label, url_encrypted, key_encrypted, tools_read, name
             from logins
             join profile_logins on profile_logins.login_id = id
             join tools on tools.login_id = id
             where profile_id = $1 and label || '__' || name = $2",
        )
        .bind(profile)
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        let Some((id, label, url, key, read, tool)) = rows.pop() else {
            return Ok(None);
        };
        if !rows.is_empty() {
            return Ok(None);
        }
        Ok(Some((self.login((id, label, url, key, read))?, tool)))
    }

    /// The names that `find` doesn't find because several logins of the profile share them.
    pub async fn shared_names(&self, profile: &str) -> anyhow::Result<Vec<String>> {
        let names = sqlx::query_scalar(
            "select label || '__' || name from logins
             join profile_logins on profile_logins.login_id = id
             join tools on tools.login_id = id
             where profile_id = $1 group by 1 having count(*) > 1",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        Ok(names)
    }

    fn login(&self, (id, label, url, key, tools_read): Row) -> anyhow::Result<Login> {
        let open = |stored: Vec<u8>| {
            self.decrypt(id, &stored)
                .with_context(|| format!("the key of the login {label:?} can't be used"))
        };
        Ok(Login {
            id,
            url: open(url)?.expose_secret().to_owned(),
            key: key.map(open).transpose()?,
            label,
            tools_read,
        })
    }

    fn encrypt(&self, login: i64, secret: &str) -> anyhow::Result<Vec<u8>> {
        let nonce = XNonce::generate();
        let payload = Payload {
            msg: secret.as_bytes(),
            aad: &login.to_be_bytes(),
        };
        let encrypted = self
            .cipher
            .encrypt(&nonce, payload)
            .map_err(|_| anyhow!("it can't be encrypted"))?;
        Ok([nonce.as_slice(), &encrypted].concat())
    }

    fn decrypt(&self, login: i64, stored: &[u8]) -> anyhow::Result<SecretString> {
        let (nonce, encrypted) = stored
            .split_first_chunk::<24>()
            .context("it's incomplete")?;
        let payload = Payload {
            msg: encrypted,
            aad: &login.to_be_bytes(),
        };
        let key = self
            .cipher
            .decrypt(&XNonce::from(*nonce), payload)
            .map_err(|_| anyhow!("it was encrypted with another KEY_FILE or for another login"))?;
        // The full error would hold the key.
        let key = String::from_utf8(key).map_err(|_| anyhow!("it isn't text"))?;
        Ok(key.into())
    }
}

/// The part of an address that is shown. What comes after the port can hold a key, and so can a user name.
fn origin(url: &str) -> String {
    Url::parse(url).map_or_else(|_| String::new(), |url| url.origin().ascii_serialization())
}

/// How an app's key, a one-time code or a session's cookie is stored.
pub(crate) fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret).to_vec()
}
