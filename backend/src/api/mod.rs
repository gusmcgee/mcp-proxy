//! What every request needs.

use crate::store::Store;

pub struct App {
    pub store: Store,
    /// Opens the connections to servers.
    pub client: reqwest::Client,
}
