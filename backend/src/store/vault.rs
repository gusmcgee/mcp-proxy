//! How secrets are stored: encrypted, or only as a hash.

use super::Store;
use anyhow::{Context, anyhow};
use chacha20poly1305::{
    XNonce,
    aead::{Aead, Generate, Payload},
};
use secrecy::SecretString;
use sha2::{Digest, Sha256};

impl Store {
    pub(super) fn encrypt(&self, login: i64, secret: &str) -> anyhow::Result<Vec<u8>> {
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

    pub(super) fn decrypt(&self, login: i64, stored: &[u8]) -> anyhow::Result<SecretString> {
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
