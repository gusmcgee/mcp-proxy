use crate::common;

use common::*;
use futures_util::future::join_all;
use serde_json::json;
use tokio::task::spawn_blocking;

const NEW: &str = "2026-07-28";
const OLD: &str = "2025-11-25";

#[tokio::test]
async fn the_official_server_tests_pass() {
    let new = TestServer::for_the_official_tests(None).await;
    let old = TestServer::for_the_official_tests(Some("refuses")).await;
    let setup = json!({
        "logins": [
            { "label": "new", "url": new.url(), "key": "" },
            { "label": "old", "url": old.url(), "key": "" },
        ],
        "profiles": [
            { "id": "newprofile", "logins": ["new"], "key": APP_KEY },
            { "id": "bothtogether", "logins": ["new", "old"], "key": OTHER_APP_KEY },
        ],
    });
    let proxy = Proxy::start_with(&setup).await;
    let runs = [
        ("newprofile", APP_KEY, "new", NEW),
        ("bothtogether", OTHER_APP_KEY, "new", OLD),
        ("bothtogether", OTHER_APP_KEY, "old", OLD),
    ];
    let runs = runs.map(|(profile, key, label, version)| {
        let url = proxy.url().replace(PROFILE, profile);
        spawn_blocking(move || official_server_tests([&url, key, label, version]))
    });
    for run in join_all(runs).await {
        run.unwrap();
    }
}
