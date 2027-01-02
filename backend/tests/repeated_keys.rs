use crate::{common, prompts::ScriptedServer};

use common::*;
use serde_json::{Value, json};

const KEY: &str = r#"Custom made-up-key-a/b"c"#;
const WITHOUT_ITS_PREFIX: &str = r#"made-up-key-a/b"c"#;
const URL_ENCODED: &str = "made-up-key-a%2Fb%22c";
const PROJECT: &str = "project-0123456789";

async fn proxy_for(server: &ScriptedServer, key: &str) -> Proxy {
    let url = format!("{}?project={PROJECT}&short=project", server.url);
    let login = json!({ "label": "work", "url": url, "key": key });
    let profile = json!({ "id": PROFILE, "logins": ["work"], "key": APP_KEY });
    Proxy::start_with(&json!({ "logins": [login], "profiles": [profile] })).await
}

async fn answer(proxy: &Proxy, script: &Value) -> Reply {
    let call = Call::new("work", "send", &script.to_string());
    proxy.call(&call).await
}

fn done(text: &str, more: &Value) -> Value {
    json!({
        "resultType": "complete",
        "content": [{ "type": "text", "text": text }],
        "structuredContent": more,
    })
}

#[tokio::test]
async fn an_app_never_gets_a_key_that_the_server_repeats() {
    let server = ScriptedServer::start().await;
    let proxy = proxy_for(&server, KEY).await;
    for key in [KEY, WITHOUT_ITS_PREFIX, URL_ENCODED] {
        let text = format!("{key} and {key}");
        let question = json!({
            "method": "elicitation/create",
            "params": {
                "mode": "form",
                "message": text,
                "requestedSchema": { "type": "object", "properties": {} },
            },
        });
        for (script, place) in [
            (
                json!({ "error": { "code": -32001, "message": text, "data": [key] } }),
                "/error/message",
            ),
            (
                done(&text, &json!({ key: [key] })),
                "/result/content/0/text",
            ),
            (
                json!({ "resultType": "input_required", "inputRequests": { "sure": question } }),
                "/result/inputRequests/sure/params/message",
            ),
        ] {
            let reply = answer(&proxy, &script).await;
            let shown = reply.message.pointer(place).and_then(Value::as_str);
            let shown = shown.unwrap_or_else(|| panic!("{place}: {reply:?}"));
            assert!(shown.ends_with("[hidden] and [hidden]"), "{reply:?}");
            assert!(!reply.text.contains(MARKERS[0]), "{reply:?}");
        }
    }
    let listed = Proxy::list_tools(&proxy.url(), APP_KEY).await;
    assert!(listed.text.contains("Bearer [hidden]"), "{listed:?}");
    assert_eq!(secrets_in(&listed.text), [""; 0]);
    assert_eq!(secrets_in(&proxy.stored()), [""; 0]);
    assert_eq!(secrets_in(&proxy.logs()), [""; 0]);
}

#[tokio::test]
async fn a_short_key_and_a_keys_prefix_arent_cut_out_of_answers() {
    for (key, text) in [
        ("project", "A project"),
        ("Signature made-up-key-work", "Signature missing"),
    ] {
        let server = ScriptedServer::start().await;
        let proxy = proxy_for(&server, key).await;
        let found = answer(&proxy, &done(text, &json!({}))).await;
        let shown = &found.message["result"]["content"][0]["text"];
        assert_eq!(shown, text, "{found:?}");
    }
}

#[tokio::test]
async fn a_key_without_a_name_in_the_address_is_hidden_in_errors() {
    const KEY: &str = "made-up-key+in/address";
    const DECODED: &str = "made-up-key in/address";
    const ORDINARY_NAME: &str = "name_of_the_project";
    let server = ScriptedServer::start().await;
    let queries = [
        KEY.to_owned(),
        format!("{KEY}=="),
        format!("{KEY}&{ORDINARY_NAME}=short"),
        format!("{ORDINARY_NAME}=short&{KEY}"),
        format!("{ORDINARY_NAME}=short&token={KEY}"),
    ];
    let labels: Vec<_> = (0..queries.len()).map(|n| format!("login-{n}")).collect();
    let logins: Vec<_> = queries
        .iter()
        .zip(&labels)
        .map(|(query, label)| {
            let url = format!("{}?{query}", server.url);
            json!({ "label": label, "url": url, "key": key_of("work") })
        })
        .collect();
    let profile = json!({ "id": PROFILE, "logins": labels, "key": APP_KEY });
    let proxy = Proxy::start_with(&json!({ "logins": logins, "profiles": [profile] })).await;
    for (query, label) in queries.iter().zip(&labels) {
        let text = format!("No access with {KEY} or {DECODED}, {ORDINARY_NAME} is wrong");
        let error = json!({ "error": { "code": -32001, "message": text } });
        let reply = proxy
            .call(&Call::new(label, "send", &error.to_string()))
            .await;
        let expected = format!("No access with [hidden] or [hidden], {ORDINARY_NAME} is wrong");
        let shown = &reply.message["error"]["message"];
        assert_eq!(shown, &expected, "{query}: {reply:?}");
    }
}

#[tokio::test]
async fn a_long_value_in_the_address_is_hidden_in_errors_and_works_in_answers() {
    let server = ScriptedServer::start().await;
    let proxy = proxy_for(&server, KEY).await;
    let text = format!("No access to {PROJECT}, a project");
    let error = json!({ "error": { "code": -32001, "message": text } });
    let failed = json!({
        "resultType": "complete",
        "isError": true,
        "content": [{ "type": "text", "text": text }],
    });
    for (script, place) in [
        (error, "/error/message"),
        (failed, "/result/content/0/text"),
    ] {
        let reply = answer(&proxy, &script).await;
        let shown = reply.message.pointer(place).unwrap();
        assert_eq!(shown, "No access to [hidden], a project", "{reply:?}");
    }

    let found = answer(&proxy, &done(PROJECT, &json!({ "project": PROJECT }))).await;
    let result = &found.message["result"];
    assert_eq!(result["content"][0]["text"], PROJECT, "{found:?}");
    let project = &result["structuredContent"]["project"];
    let next = done("Opened", &json!({ "opened": project }));
    assert!(answer(&proxy, &next).await.worked());
    let calls = server.calls.lock().unwrap();
    let arrived = calls.last().unwrap()["arguments"]["text"].as_str().unwrap();
    assert!(arrived.contains(PROJECT), "{arrived}");
}
