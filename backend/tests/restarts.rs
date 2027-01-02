use crate::common;

use common::{old_app::OldApp, *};
use serde_json::json;

const NOT_KNOWN: &str = "The connection to the proxy broke off before the answer came, so it isn't known \
                         whether the call went through. Check that before you try again.";

async fn proxy_for(server: &TestServer) -> Proxy {
    let setup = json!({
        "logins": [{ "label": "notes", "url": server.url(), "key": "" }],
        "profiles": [{ "id": PROFILE, "logins": ["notes"], "key": APP_KEY }],
    });
    Proxy::start_with(&setup).await
}

#[tokio::test]
async fn an_open_app_hears_at_once_which_calls_a_crash_cut_off() {
    let server = TestServer::open_and_working().await;
    let mut proxy = proxy_for(&server).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let odd_number = json!("the \"5th\" call / größer ~+%");
    let mut silent = app
        .begin_as(odd_number, &Call::new("notes", "work", "silent"))
        .await;
    let mut asking = app.begin(&Call::new("notes", "delete", "asking")).await;
    server.works_on(&["silent"]).await;
    app.ask_for_the_rest(&mut asking).await;
    asking.question().await;

    proxy.kill_and_start_again().await;
    let mut later = Vec::new();
    for text in ["later", "last"] {
        later.push(app.begin(&Call::new("notes", "work", text)).await);
    }
    server.works_on(&["later", "last"]).await;
    for call in [&mut silent, &mut asking] {
        assert_eq!(call.next().await, None);
        app.ask_for_the_rest(call).await;
        assert_eq!(call.end().await["error"]["message"], NOT_KNOWN);
        assert_eq!(call.next().await, None);
    }
    for (call, text) in later.iter_mut().zip(["later", "last"]) {
        app.ask_for_the_rest(call).await;
        server.finish(text).await;
        let answer = call.end().await;
        let text = format!("open finished {text}");
        assert_eq!(answer["result"]["content"][0]["text"], text, "{answer}");
    }
}

#[tokio::test]
async fn an_answer_still_comes_when_only_the_connection_broke() {
    let server = TestServer::asking(&["work"]).await;
    let proxy = Proxy::start(&server, &logins(&["work"]), &["work"]).await;
    let app = OldApp::open(&proxy, APP_KEY).await;
    let mut call = app.begin(&Call::new("work", "delete_all", "x")).await;
    for _ in 0..2 {
        let question = call.question().await;
        app.ask_for_the_rest(&mut call).await;
        assert_eq!(app.answer(&question, "accept").await, 202);
    }
    let answer = call.end().await;
    assert!(answer["result"]["content"].is_array(), "{answer}");
    assert_eq!(server.deleted().await, ["x"]);
}
