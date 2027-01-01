use super::Store;
use anyhow::{Context, anyhow, ensure};
use chacha20poly1305::{
    XNonce,
    aead::{Aead, Generate, Payload},
};
use secrecy::SecretString;
use sha2::{Digest, Sha256};

const KEY_CHECK: &[u8] = b"key check";
const DOESNT_FIT: &str = "the key in KEY_FILE doesn't fit this database. Put the key back that belongs to it. \
                          If that one is lost, nothing opens the saved logins, and you have to begin with an empty \
                          database";

impl Store {
    pub(super) async fn check_key(&self) -> anyhow::Result<()> {
        let saved: Option<Vec<u8>> = sqlx::query_scalar("select encrypted from key_check")
            .fetch_optional(&self.pool)
            .await?;
        let check = match saved {
            Some(check) => check,
            None => {
                ensure!(self.opens_logins().await?, DOESNT_FIT);
                self.save_key_check().await?
            }
        };
        self.decrypt(KEY_CHECK, &check).context(DOESNT_FIT)?;
        Ok(())
    }

    async fn opens_logins(&self) -> anyhow::Result<bool> {
        let logins: Vec<(i64, Vec<u8>)> = sqlx::query_as("select id, key_encrypted from logins")
            .fetch_all(&self.pool)
            .await?;
        let mut keys = logins.iter();
        Ok(logins.is_empty() || keys.any(|(id, key)| self.decrypt_for(*id, key).is_ok()))
    }

    async fn save_key_check(&self) -> anyhow::Result<Vec<u8>> {
        let the_first_one_saved = sqlx::query_scalar(
            "insert into key_check (encrypted) values ($1)
             on conflict (one) do update set one = true returning encrypted",
        )
        .bind(self.encrypt(KEY_CHECK, "")?)
        .fetch_one(&self.pool)
        .await?;
        Ok(the_first_one_saved)
    }

    pub(super) fn encrypt_for(&self, login: i64, secret: &str) -> anyhow::Result<Vec<u8>> {
        self.encrypt(&login.to_be_bytes(), secret)
    }

    pub(super) fn decrypt_for(&self, login: i64, stored: &[u8]) -> anyhow::Result<SecretString> {
        self.decrypt(&login.to_be_bytes(), stored)
    }

    fn encrypt(&self, only_for: &[u8], secret: &str) -> anyhow::Result<Vec<u8>> {
        let nonce = XNonce::generate();
        let payload = Payload {
            msg: secret.as_bytes(),
            aad: only_for,
        };
        let encrypted = self
            .cipher
            .encrypt(&nonce, payload)
            .map_err(|_| anyhow!("it can't be encrypted"))?;
        Ok([nonce.as_slice(), &encrypted].concat())
    }

    fn decrypt(&self, only_for: &[u8], stored: &[u8]) -> anyhow::Result<SecretString> {
        let (nonce, encrypted) = stored
            .split_first_chunk::<24>()
            .context("it's incomplete")?;
        let payload = Payload {
            msg: encrypted,
            aad: only_for,
        };
        let key = self
            .cipher
            .decrypt(&XNonce::from(*nonce), payload)
            .map_err(|_| anyhow!("it was encrypted with another KEY_FILE or for another login"))?;
        let key = String::from_utf8(key).map_err(|_| anyhow!("it isn't text"))?;
        Ok(key.into())
    }
}

pub(crate) fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret).to_vec()
}
