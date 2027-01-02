#![allow(
    dead_code,
    unused_imports,
    reason = "each test file uses a part of this"
)]

mod answers;
mod api;
mod app;
mod browser;
mod containers;
mod database;
mod forwarder;
mod oauth;
pub mod old_app;
mod other_program;
mod pages {
    mod activity;
    mod home;
    mod logins;
}
mod proxy;
mod session;
mod sign_in;
mod test_server;
mod trap;

pub use answers::*;
pub use app::*;
pub use browser::*;
pub use containers::*;
pub use database::*;
pub use forwarder::*;
pub use oauth::*;
pub use other_program::*;
pub use proxy::*;
pub use session::*;
pub use sign_in::*;
pub use test_server::*;
pub use trap::*;

use reqwest::{StatusCode, header::HeaderMap};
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

pub const PROFILE: &str = "k3v9x2m7q4";
pub const APP_KEY: &str = "made-up-key-app";
pub const OTHER_APP_KEY: &str = "made-up-key-other-app";

const MARKER: &str = "made-up-key-";
const MARKER_IN_HEX: &str = "6d6164652d75702d6b65792d";
const MARKER_IN_BASE64: &str = "bWFkZS11cC1rZXkt";
const MARKER_IN_BASE64_AFTER_ONE_BYTE: &str = "1hZGUtdXAta2V5L";
const MARKER_IN_BASE64_AFTER_TWO_BYTES: &str = "tYWRlLXVwLWtleS";
pub const MARKERS: [&str; 5] = [
    MARKER,
    MARKER_IN_HEX,
    MARKER_IN_BASE64,
    MARKER_IN_BASE64_AFTER_ONE_BYTE,
    MARKER_IN_BASE64_AFTER_TWO_BYTES,
];

pub fn with_newer_tools(before: &Value, after: &Value) -> Value {
    assert_ne!(before["tools_from"], after["tools_from"], "{after}");
    let mut expected = before.clone();
    expected["tools_from"] = after["tools_from"].clone();
    expected
}

pub fn secrets_in(text: &str) -> Vec<&str> {
    let marked = |line: &&str| MARKERS.iter().any(|marker| line.contains(marker));
    text.lines().filter(marked).collect()
}

pub fn key_of(account: &str) -> String {
    format!("{MARKER}{account}")
}

pub fn random() -> fastrand::Rng {
    let seed = env::var("TEST_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(1);
    println!("TEST_SEED={seed}");
    fastrand::Rng::with_seed(seed)
}

pub async fn wait_for<T>(what: &str, mut attempt: impl AsyncFnMut() -> Option<T>) -> T {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        if let Some(found) = attempt().await {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what} didn't come within 30 seconds")
}
