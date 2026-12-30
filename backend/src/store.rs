//! Everything that is kept in Postgres. Here is what opens it, and the keys that apps use.

pub(crate) mod access;
mod dashboard;

mod app_sessions;
mod logins;
mod profiles;
mod tools;
mod vault;

use crate::settings::Settings;
use anyhow::{Context, ensure};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use secrecy::{ExposeSecret, SecretString};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::time::Duration;

pub use logins::Login;
pub use profiles::Profile;
pub use tools::{Route, SavedTool};
pub(crate) use vault::hash;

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
            .set_ignore_missing(true)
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
}
