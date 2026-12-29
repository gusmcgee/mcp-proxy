//! Starts everything a test needs, and uses the proxy from outside like any app would.
//! The test server's own record is the judge. What the proxy or Claude Code reports proves nothing.
//!
//! What this expects from the programs, before any page exists to set things up:
//! - `backend` reads DATABASE_URL, KEY_FILE (32 bytes) and LISTEN, and logs "listening on ADDRESS" once it's ready.
//! - `seed` reads the first two, and {"logins": [{label, url, key}], "profiles": [{id, logins, key}]} on its input.
//!   It isn't part of the app. A profile's key is the one that its app uses.
//! - A profile's URL is PUBLIC_ADDRESS/p/ID/mcp.
//!
//! From step 2 on, `backend` also reads:
//! - PUBLIC_ADDRESS, what apps use, without a path. DASHBOARD_PORT, the dashboard's port on the same host.
//! - LISTEN_DASHBOARD, where it serves `/api` for the dashboard's web server and nobody else.
//! - TEST_CLOCK, in debug builds only: a file with the number of seconds to add to the time, read at every use.
//!
//! As long as there's no password, it logs "The one-time code for the dashboard is CODE" at each start.
//! The image from `dashboard/` reads LISTEN and BACKEND, the address of LISTEN_DASHBOARD.
#![allow(dead_code, unused_imports)] // Each test file uses a part of this.

mod api;
mod app;
mod browser;
mod containers;
mod database;
mod oauth;
pub mod old_app;
/// What someone does on each page of the dashboard.
mod pages {
    mod home;
}
mod proxy;
mod session;
mod test_server;

pub use app::*;
pub use browser::*;
pub use containers::*;
pub use database::*;
pub use oauth::*;
pub use proxy::*;
pub use session::*;
pub use test_server::*;

use reqwest::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Connection;
use std::{
    env, fs,
    net::{IpAddr, TcpListener, UdpSocket},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::LazyLock,
    thread,
    time::{Duration, Instant},
};

const POSTGRES: &str =
    "postgres:18-alpine@sha256:8b91ad9fee480dd9c050dd82285299bd6922db2a7cf19afb00fdb936ec561ce5";

/// The profile that the tests use, and its one app's key.
pub const PROFILE: &str = "k3v9x2m7q4";
pub const APP_KEY: &str = "made-up-key-app";
/// The key of another profile, which holds every login that a test leaves out of the first one.
pub const OTHER_APP_KEY: &str = "made-up-key-other-app";

/// Every made-up key contains the first of these. The others are how it looks as hex and as base64.
pub const MARKERS: [&str; 3] = [
    "made-up-key-",
    "6d6164652d75702d6b65792d",
    "bWFkZS11cC1rZXkt",
];

/// The made-up key of the account with this name.
pub fn key_of(account: &str) -> String {
    format!("made-up-key-{account}")
}

/// The same numbers on every run, unless TEST_SEED is set. A failed test shows the seed.
pub fn random() -> fastrand::Rng {
    let seed = env::var("TEST_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(1);
    println!("TEST_SEED={seed}");
    fastrand::Rng::with_seed(seed)
}

/// Repeats `attempt` until it returns something.
pub async fn wait_for<T>(what: &str, mut attempt: impl AsyncFnMut() -> Option<T>) -> T {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if let Some(found) = attempt().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} didn't start within 30 seconds")
}
