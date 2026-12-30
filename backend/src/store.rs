//! Everything that is kept in Postgres. Here is what opens it, and the keys that apps use.

mod dashboard;

mod app_sessions;
mod logins;
mod profiles;
mod tools;

use crate::settings::Settings;
use anyhow::{Context, anyhow, ensure};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, Generate, Payload},
};
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::time::Duration;

pub use logins::Login;
pub use profiles::Profile;

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
    cipher: XChaCha20Poly1305,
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

/// How an app's key, a one-time code or a session's cookie is stored.
pub(crate) fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret).to_vec()
}
