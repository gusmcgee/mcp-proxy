//! The part for the dashboard, used without the dashboard's web server in front.

use super::{Proxy, Reply};
use serde_json::Value;

impl Proxy {
    /// Sends a request as a page of the dashboard would. A body of `null` sends none.
    pub async fn api(&self, method: &str, path: &str, body: &Value) -> Reply {
        self.api_from(Some(&self.dashboard()), method, path, body)
            .await
    }

    /// The same, from a page of this origin.
    pub async fn api_from(
        &self,
        origin: Option<&str>,
        method: &str,
        path: &str,
        body: &Value,
    ) -> Reply {
        let headers: Vec<_> = origin
            .map(|origin| ("origin", origin))
            .into_iter()
            .collect();
        send_api(self.ports.api, &headers, method, path, body)
            .await
            .0
    }
}

/// Sends a request to the backend on this port. Returns the answer, and the cookie that it sets.
pub(super) async fn send_api(
    port: u16,
    headers: &[(&str, &str)],
    method: &str,
    path: &str,
    body: &Value,
) -> (Reply, Option<String>) {
    let url = format!("http://127.0.0.1:{port}{path}");
    let mut request = reqwest::Client::new().request(method.parse().unwrap(), url);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    if !body.is_null() {
        request = request.json(body);
    }
    let response = request.send().await.unwrap();
    let headers = response.headers();
    assert_eq!(headers["cache-control"], "no-store", "{method} {path}");
    let cookie = headers
        .get("set-cookie")
        .map(|cookie| cookie.to_str().unwrap().to_owned());
    let status = response.status();
    let text = response.text().await.unwrap();
    let reply = Reply {
        status,
        message: serde_json::from_str(&text).unwrap_or_default(),
        text,
    };
    (reply, cookie)
}

impl Proxy {
    /// The dashboard's part of the backend, without its web server.
    pub fn dashboard_api(&self) -> String {
        format!("http://127.0.0.1:{}", self.ports.api)
    }
}
