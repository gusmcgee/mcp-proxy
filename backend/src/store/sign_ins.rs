use super::Store;
use crate::signin::oauth::SignIn;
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
        login: i64,
        version_it_replaces: i64,
        new: &SignIn,
    ) -> anyhow::Result<Option<i32>> {
        let access_version = sqlx::query_scalar(
            "update logins
             set sign_in_encrypted = $3, sign_in_version = sign_in_version + 1,
                 access_version = access_version + 1, problem = null,
                 reason = null
             where id = $1 and sign_in_version = $2 returning access_version",
        )
        .bind(login)
        .bind(version_it_replaces)
        .bind(self.seal_sign_in(login, new)?)
        .fetch_optional(&self.pool)
        .await?;
        Ok(access_version)
    }

    pub(super) fn seal_sign_in(&self, login: i64, sign_in: &SignIn) -> anyhow::Result<Vec<u8>> {
        self.encrypt_for(login, &serde_json::to_string(sign_in)?)
    }

    pub(super) fn open_sign_in(&self, login: i64, sealed: &[u8]) -> anyhow::Result<SignIn> {
        let opened = self.decrypt_for(login, sealed)?;
        serde_json::from_str(opened.expose_secret()).map_err(|_| anyhow!("it isn't a sign-in"))
    }
}
