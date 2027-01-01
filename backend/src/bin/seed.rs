#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::dbg_macro,
        clippy::print_stdout,
        clippy::let_underscore_must_use
    )
)]

use anyhow::Context;
use backend::{settings::Settings, store::Store};
use secrecy::SecretString;
use serde::Deserialize;
use std::{collections::BTreeMap, io};

#[derive(Deserialize)]
struct Setup {
    logins: Vec<Login>,
    profiles: Vec<Profile>,
}

#[derive(Deserialize)]
struct Login {
    label: String,
    url: String,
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
        store
            .add_login(&login.label, &login.url, &login.key)
            .await
            .with_context(|| format!("the login {:?} can't be added", login.label))?;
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
