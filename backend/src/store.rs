pub(crate) mod access;
mod dashboard;

mod app_sessions;
pub(crate) mod calls;
mod logins;
mod profiles;
mod sign_ins;
mod tools;
mod vault;

use crate::settings::Settings;
use anyhow::Context;
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use secrecy::{ExposeSecret, SecretString};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::time::Duration;

pub use logins::{Credential, Login, LoginProblem, NewLogin, NotAdded, Reason};
pub use profiles::{LoginInProfile, NotMade, Profile};
pub use tools::{Effect, Found, Route};
pub(crate) use vault::hash;

#[derive(Clone)]
pub struct Store {
    pool: PgPool,
    cipher: XChaCha20Poly1305,
}

impl Store {
    pub async fn open(settings: &Settings) -> anyhow::Result<Self> {
        let pool = PgPoolOptions::new()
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
        let store = Self { pool, cipher };
        store.check_key().await?;
        Ok(store)
    }

    pub async fn check(&self) -> anyhow::Result<()> {
        sqlx::query("select 1").execute(&self.pool).await?;
        Ok(())
    }

    // Postgres can't hold a zero in a text, or index more than 2,704 bytes.
    pub fn can_hold(text: &str) -> bool {
        !text.contains('\0') && text.len() <= 1000
    }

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
            let login = sqlx::query_scalar("select id from logins where label = $1")
                .bind(label)
                .fetch_optional(&mut *transaction)
                .await?
                .with_context(|| format!("no login is called {label:?}"))?;
            self.put_in_profile(&mut transaction, id, login).await?;
        }
        sqlx::query("insert into app_keys (hash, profile_id) values ($1, $2)")
            .bind(hash(app_key.expose_secret()))
            .bind(id)
            .execute(&mut *transaction)
            .await?;
        transaction.commit().await?;
        Ok(())
    }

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
