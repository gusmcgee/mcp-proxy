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
        let url = format!("http://127.0.0.1:{}{path}", self.ports.api);
        let mut request = reqwest::Client::new().request(method.parse().unwrap(), url);
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        if !body.is_null() {
            request = request.json(body);
        }
        let response = request.send().await.unwrap();
        let headers = response.headers();
        assert_eq!(headers["cache-control"], "no-store", "{method} {path}");
        let status = response.status();
        let text = response.text().await.unwrap();
        Reply {
            status,
            message: serde_json::from_str(&text).unwrap_or_default(),
            text,
        }
    }
}
