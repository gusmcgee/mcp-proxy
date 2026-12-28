//! What the dashboard uses, on a port of its own. Also everything that a request on either port needs.

mod apps;
pub mod password;
mod profiles;

use crate::{access::Access, settings::Addresses, store::Store};
use axum::Router;
use std::sync::Arc;

pub struct App {
    pub store: Store,
    /// Opens the connections to servers.
    pub client: reqwest::Client,
    pub addresses: Addresses,
    pub access: Access,
    pub password: password::Password,
}

pub fn router(app: Arc<App>) -> Router {
    Router::new().with_state(app)
}
