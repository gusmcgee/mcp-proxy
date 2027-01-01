use crate::common;

use axum::{Router, http::header::CONNECTION, routing::get};
use common::*;
use serde_json::json;
use std::{thread, time::Duration};
use tokio::net::TcpListener;

#[tokio::test(flavor = "multi_thread")]
async fn networks_that_come_and_go_dont_stop_the_browsers_requests() {
    let answer = async || ([(CONNECTION, "close")], "hello");
    let router = Router::new().route("/", get(answer).put(answer));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async { axum::serve(listener, router).await });

    let mut browser = Browser::open_at(address);
    let changes = thread::spawn(|| {
        for _ in 0..3 {
            thread::sleep(Duration::from_millis(300));
            make_and_remove_a_network();
        }
    });
    browser.ask_for(5);
    changes.join().unwrap();
    assert_eq!(browser.failed_requests(), json!([]));
}
