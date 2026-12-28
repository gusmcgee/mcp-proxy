//! The dashboard's password, and who is signed in with it.

use super::App;
use crate::store::Store;

pub struct Password;

impl Password {
    pub async fn start(_: &Store) -> anyhow::Result<Self> {
        Ok(Self)
    }
}

/// Deletes what has expired.
pub async fn tidy(_: &App) -> anyhow::Result<()> {
    Ok(())
}
