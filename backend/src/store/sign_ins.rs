use super::{Login, Store};
use crate::signin::oauth::{Client, SignIn};
use anyhow::anyhow;
use secrecy::ExposeSecret;

impl Store {
    pub async fn sign_in(&self, login: i64) -> anyhow::Result<Option<(SignIn, i64)>> {
        let saved: Option<(Option<Vec<u8>>, i64)> =
            sqlx::query_as("select sign_in_encrypted, sign_in_version from logins where id = $1")
                .bind(login)
                .fetch_optional(&self.pool)
                .await?;
        let Some((Some(sealed), version)) = saved else {
            return Ok(None);
        };
        Ok(Some((self.open_sign_in(login, &sealed)?, version)))
    }

    pub async fn save_sign_in(
        &self,
        login: i64,
        version_it_replaces: i64,
        new: &SignIn,
    ) -> anyhow::Result<bool> {
        let saved = sqlx::query(
            "update logins set sign_in_encrypted = $3, sign_in_version = sign_in_version + 1
             where id = $1 and sign_in_version = $2",
        )
        .bind(login)
        .bind(version_it_replaces)
        .bind(self.seal_sign_in(login, new)?)
        .execute(&self.pool)
        .await?;
        Ok(saved.rows_affected() == 1)
    }

    pub async fn replace_sign_in(
        &self,
        login: &Login,
        version_it_replaces: i64,
        new: &SignIn,
    ) -> anyhow::Result<Option<i32>> {
        let access_version = sqlx::query_scalar(
            "update logins
             set sign_in_encrypted = $3, sign_in_version = sign_in_version + 1,
                 access_version = access_version + 1, problem = null,
                 reason = null
             where id = $1 and sign_in_version = $2 and access_version = $4
             returning access_version",
        )
        .bind(login.id)
        .bind(version_it_replaces)
        .bind(self.seal_sign_in(login.id, new)?)
        .bind(login.access_version)
        .fetch_optional(&self.pool)
        .await?;
        Ok(access_version)
    }

    pub async fn correct_client(&self, login: i64, client: &Client) -> anyhow::Result<()> {
        let mut change = self.pool.begin().await?;
        let saved: Option<(Option<Vec<u8>>, bool)> = sqlx::query_as(
            "select sign_in_encrypted, problem is not distinct from 'client_id'
             from logins where id = $1 for update",
        )
        .bind(login)
        .fetch_optional(&mut *change)
        .await?;
        let Some((Some(sealed), is_rejected)) = saved else {
            return Ok(());
        };
        let mut sign_in = self.open_sign_in(login, &sealed)?;
        let [old, new] = [&sign_in.client, client]
            .map(|client| client.secret.as_ref().map(ExposeSecret::expose_secret));
        if !sign_in.client.is_same(client) || (old == new && !is_rejected) {
            return Ok(());
        }
        sign_in.client = client.clone();
        sqlx::query(
            "update logins
             set sign_in_encrypted = $2, sign_in_version = sign_in_version + 1,
                 access_version = access_version + 1,
                 problem = case when $3 then null else problem end,
                 reason = case when $3 then null else reason end
             where id = $1",
        )
        .bind(login)
        .bind(self.seal_sign_in(login, &sign_in)?)
        .bind(is_rejected)
        .execute(&mut *change)
        .await?;
        change.commit().await?;
        Ok(())
    }

    pub(super) fn seal_sign_in(&self, login: i64, sign_in: &SignIn) -> anyhow::Result<Vec<u8>> {
        self.encrypt_for(login, &serde_json::to_string(sign_in)?)
    }

    pub(super) fn open_sign_in(&self, login: i64, sealed: &[u8]) -> anyhow::Result<SignIn> {
        let opened = self.decrypt_for(login, sealed)?;
        serde_json::from_str(opened.expose_secret()).map_err(|_| anyhow!("it isn't a sign-in"))
    }
}
