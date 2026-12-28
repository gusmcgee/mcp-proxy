//! What apps get when they sign in through the browser.

use crate::{api::App, settings::Addresses, store::Store};
use axum::Router;
use std::sync::Arc;

pub struct Access;

impl Access {
    pub fn new(_: &Store, _: &Addresses) -> anyhow::Result<Self> {
        Ok(Self)
    }
}

/// The parts of the sign-in that apps call themselves.
pub fn routes(_: &Arc<App>) -> Router<Arc<App>> {
    Router::new()
}

/// Deletes what has expired.
pub async fn tidy(_: &App) -> anyhow::Result<()> {
    Ok(())
}
