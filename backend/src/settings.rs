use anyhow::{Context, anyhow, ensure};
use secrecy::{SecretBox, SecretString};
use std::{env, fs, net::SocketAddr, num::NonZeroU16, path::PathBuf};
use url::Url;

pub struct Settings {
    pub database_url: SecretString,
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

#[derive(Clone)]
pub struct Addresses {
    pub public: String,
    pub dashboard: String,
    pub name: String,
}

impl Addresses {
    pub fn read() -> anyhow::Result<Self> {
        let port: NonZeroU16 = variable("DASHBOARD_PORT")?
            .parse()
            .context("DASHBOARD_PORT must be a port, such as 8443")?;
        Self::new(&variable("PUBLIC_ADDRESS")?, port.get())
    }

    pub fn new(public: &str, dashboard_port: u16) -> anyhow::Result<Self> {
        let wrong = "PUBLIC_ADDRESS must be https and a name, such as https://machine.example, or http://localhost. \
                     A port may follow, but nothing else";
        let mut url = Url::parse(public).context(wrong)?;
        let name = url.host_str().context(wrong)?.to_owned();
        let safe = url.scheme() == "https" || (url.scheme() == "http" && name == "localhost");
        let origin = url.origin().ascii_serialization();
        let nothing_follows = url.as_str() == format!("{origin}/");
        ensure!(safe && nothing_follows, wrong);
        url.set_port(Some(dashboard_port))
            .map_err(|()| anyhow!(wrong))?;
        Ok(Self {
            public: origin,
            dashboard: url.origin().ascii_serialization(),
            name,
        })
    }

    pub fn include(&self, url: &Url) -> bool {
        [&self.public, &self.dashboard].contains(&&url.origin().ascii_serialization())
    }

    pub fn profile(&self, id: &str) -> String {
        format!("{}/p/{id}/mcp", self.public)
    }
}

pub fn localhost_socket() -> Option<PathBuf> {
    env::var_os("LOCALHOST_SOCKET").map(PathBuf::from)
}

pub fn listen(variable_name: &str) -> anyhow::Result<SocketAddr> {
    variable(variable_name)?.parse().with_context(|| {
        format!("{variable_name} must be an address and a port, such as 127.0.0.1:8000")
    })
}

fn variable(name: &str) -> anyhow::Result<String> {
    env::var(name).map_err(|_| anyhow!("{name} isn't set, or isn't plain text"))
}
