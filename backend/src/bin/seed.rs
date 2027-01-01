#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::dbg_macro,
        clippy::print_stdout,
        clippy::let_underscore_must_use
    )
)]

use anyhow::{Context, anyhow};
use backend::{
    settings::Settings,
    store::{Credential, NewLogin, Store},
};
use secrecy::SecretString;
use serde::Deserialize;
use std::{collections::BTreeMap, io};
use url::Url;

#[derive(Deserialize)]
struct Setup {
    logins: Vec<Login>,
    profiles: Vec<Profile>,
}

#[derive(Deserialize)]
struct Login {
    label: String,
    url: Url,
    key: SecretString,
}

#[derive(Deserialize)]
struct Profile {
    id: String,
    #[serde(rename = "logins")]
    login_labels: Vec<String>,
    #[serde(rename = "key")]
    app_key: SecretString,
    #[serde(default, rename = "tools")]
    tools_on_by_login: BTreeMap<String, Vec<String>>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let settings = Settings::read()?;
    let setup: Setup = serde_json::from_reader(io::stdin()).context("the setup can't be read")?;
    let store = Store::open(&settings).await?;
    let already_filled = !store.profiles().await?.is_empty();
    if already_filled {
        return Ok(());
    }
    for login in setup.logins {
        let new = NewLogin {
            label: login.label,
            url: login.url,
            note: String::new(),
            credential: Credential::Key {
                header: None,
                key: login.key,
            },
            profiles: Vec::new(),
        };
        store
            .add_login(&new)
            .await?
            .map_err(|why| anyhow!("the login {:?} can't be added: {why:?}", new.label))?;
    }
    for profile in setup.profiles {
        store
            .add_profile(&profile.id, &profile.login_labels, &profile.app_key)
            .await
            .with_context(|| format!("the profile {:?} can't be added", profile.id))?;
        for (label, tools) in profile.tools_on_by_login {
            store
                .switch_on_before_any_list(&profile.id, &label, &tools)
                .await
                .with_context(|| format!("the tools of {label:?} can't be switched on"))?;
        }
    }
    Ok(())
}
