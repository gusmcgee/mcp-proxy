use super::{Proxy, Reply};
use serde_json::Value;

impl Proxy {
    pub async fn api(&self, method: &str, path: &str, body: &Value) -> Reply {
        self.api_from(Some(&self.dashboard()), method, path, body)
            .await
    }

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
        send_api(self.ports.api, &headers, method, path, body).await
    }
}

pub(super) async fn send_api(
    port: u16,
    headers: &[(&str, &str)],
    method: &str,
    path: &str,
    body: &Value,
) -> Reply {
    let url = format!("http://localhost:{port}{path}");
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
    assert!(
        !headers.contains_key("set-cookie"),
        "{method} {path} sets a cookie, which a browser sends to every port of a host, so to other programs too"
    );
    let status = response.status();
    let text = response.text().await.unwrap();
    Reply {
        status,
        message: serde_json::from_str(&text).unwrap_or_default(),
        text,
    }
}

impl Proxy {
    pub fn dashboard_api(&self) -> String {
        format!("http://localhost:{}", self.ports.api)
    }
}
