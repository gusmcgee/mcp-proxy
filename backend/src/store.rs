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
use sqlx::{FromRow, PgPool, postgres::PgPoolOptions};
use std::{collections::BTreeMap, time::Duration};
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

/// A login as Postgres holds it.
#[derive(FromRow)]
struct Row {
    id: i64,
    label: String,
    url: String,
    url_encrypted: Option<Vec<u8>>,
    key_encrypted: Vec<u8>,
    tools_read: bool,
}

/// A login, and the tool that was looked for: what its server calls it, and whether it wants headers.
#[derive(FromRow)]
struct Found {
    #[sqlx(flatten)]
    login: Row,
    name: String,
    wants_headers: bool,
}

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
        Ok(Self { pool, cipher })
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
            "select id, label, url, url_encrypted, key_encrypted, tools_read
             from logins join profile_logins on login_id = id
             where profile_id = $1 order by label",
        )
        .bind(profile)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(|row| self.login(row)).collect()
    }

    /// Saves all the tools a login has now, in place of the ones it had. Leaves out names that it can't hold.
    ///
    /// Each comes with whether it wants some of its parameters repeated as headers.
    pub async fn save_tools(&self, login: i64, tools: &[(String, bool)]) -> anyhow::Result<()> {
        let mut now = BTreeMap::new();
        for (name, wants_headers) in tools.iter().filter(|(name, _)| Self::can_hold(name)) {
            *now.entry(name.as_str()).or_default() |= wants_headers;
        }
        let (read, names, wants): (bool, Vec<String>, Vec<bool>) = sqlx::query_as(
            "select tools_read,
                    array(select name from tools where login_id = id order by name),
                    array(select wants_headers from tools where login_id = id order by name)
             from logins where id = $1",
        )
        .bind(login)
        .fetch_one(&self.pool)
        .await?;
        // Every listing ends up here, and the tools rarely change.
        if read && now == names.iter().map(String::as_str).zip(wants).collect() {
            return Ok(());
        }
        let (names, wants): (Vec<_>, Vec<_>) = now.into_iter().unzip();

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
        sqlx::query(
            "insert into tools (login_id, name, wants_headers)
             select $1, * from unnest($2::text[], $3::boolean[])",
        )
        .bind(login)
        .bind(names)
        .bind(wants)
        .execute(&mut *transaction)
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Which login of the profile a call to `name` goes to, what its server calls that tool, and whether the tool wants
    /// headers.
    ///
    /// Names are compared whole and never split. `a_` with the tool `x` and `a` with the tool `_x` are both `a___x`,
    /// and a name that two logins share belongs to neither.
    pub async fn find(
        &self,
        profile: &str,
        name: &str,
    ) -> anyhow::Result<Option<(Login, String, bool)>> {
        if name.contains('\0') {
            return Ok(None);
        }
        let mut rows: Vec<Found> = sqlx::query_as(
            "select id, label, url, url_encrypted, key_encrypted, tools_read, name, wants_headers
             from logins
             join profile_logins on profile_logins.login_id = id
             join tools on tools.login_id = id
             where profile_id = $1 and label || '__' || name = $2",
        )
        .bind(profile)
        .bind(name)
        .fetch_all(&self.pool)
        .await?;
        let Some(Found {
            login,
            name,
            wants_headers,
        }) = rows.pop()
        else {
            return Ok(None);
        };
        if !rows.is_empty() {
            return Ok(None);
        }
        Ok(Some((self.login(login)?, name, wants_headers)))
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

    fn login(&self, row: Row) -> anyhow::Result<Login> {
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
