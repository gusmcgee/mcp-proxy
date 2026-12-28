//! What the programs need to know before they can start, from environment variables.

use anyhow::{Context, anyhow};
use secrecy::{SecretBox, SecretString};
use std::{env, fs, net::SocketAddr};

pub struct Settings {
    pub database_url: SecretString,
    /// Encrypts the logins' keys. It comes from a file, because the database must not hold it.
    pub key: SecretBox<[u8; 32]>,
}

impl Settings {
    pub fn read() -> anyhow::Result<Self> {
        let path = variable("KEY_FILE")?;
        let key = fs::read(&path).with_context(|| format!("KEY_FILE can't be read: {path}"))?;
        let key = <Box<[u8; 32]>>::try_from(key).map_err(|key| {
            let length = key.len();
            anyhow!("KEY_FILE must hold exactly 32 bytes, but {path} has {length}")
        })?;
        Ok(Self {
            database_url: variable("DATABASE_URL")?.into(),
            key: SecretBox::new(key),
        })
    }
}

/// The address that the proxy listens on.
pub fn listen() -> anyhow::Result<SocketAddr> {
    variable("LISTEN")?
        .parse()
        .context("LISTEN must be an address and a port, such as 127.0.0.1:8000")
}

fn variable(name: &str) -> anyhow::Result<String> {
    // The error itself can hold the value, which may be secret.
    env::var(name).map_err(|_| anyhow!("{name} isn't set, or isn't plain text"))
}
