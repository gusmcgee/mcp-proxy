//! What the programs need to know before they can start, from environment variables.

use anyhow::{Context, anyhow, ensure};
use secrecy::{SecretBox, SecretString};
use std::{env, fs, net::SocketAddr};
use url::Url;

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

/// Where the browser and the apps find everything. Each is an origin, without a slash at the end.
#[derive(Clone)]
pub struct Addresses {
    /// What apps use.
    pub public: String,
    /// The dashboard's, on another port of the same machine.
    pub dashboard: String,
    /// The host name of both.
    pub name: String,
}

impl Addresses {
    pub fn read() -> anyhow::Result<Self> {
        let port = match env::var_os("DASHBOARD_PORT") {
            None => 8443,
            Some(port) => port
                .to_str()
                .and_then(|port| port.parse().ok())
                .filter(|port| *port != 0)
                .context("DASHBOARD_PORT must be a port, such as 8443")?,
        };
        Self::new(&variable("PUBLIC_ADDRESS")?, port)
    }

    pub fn new(public: &str, dashboard_port: u16) -> anyhow::Result<Self> {
        // The value isn't repeated, because it could hold a password.
        let wrong = "PUBLIC_ADDRESS must be https and a name, such as https://machine.example, or http://localhost. \
                     A port may follow, but nothing else";
        let mut url = Url::parse(public).context(wrong)?;
        let name = url.host_str().context(wrong)?.to_owned();
        let safe = url.scheme() == "https" || (url.scheme() == "http" && name == "localhost");
        let origin = url.origin().ascii_serialization();
        // Whatever else the address has would come after this.
        ensure!(safe && url.as_str() == format!("{origin}/"), wrong);
        url.set_port(Some(dashboard_port))
            .map_err(|()| anyhow!(wrong))?;
        Ok(Self {
            public: origin,
            dashboard: url.origin().ascii_serialization(),
            name,
        })
    }

    /// The URL of the profile with this ID.
    pub fn profile(&self, id: &str) -> String {
        format!("{}/p/{id}/mcp", self.public)
    }
}

/// The address to listen on that the variable `name` holds.
pub fn listen(name: &str) -> anyhow::Result<SocketAddr> {
    variable(name)?
        .parse()
        .with_context(|| format!("{name} must be an address and a port, such as 127.0.0.1:8000"))
}

fn variable(name: &str) -> anyhow::Result<String> {
    // The error itself can hold the value, which may be secret.
    env::var(name).map_err(|_| anyhow!("{name} isn't set, or isn't plain text"))
}
