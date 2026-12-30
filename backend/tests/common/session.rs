//! Someone who is signed in on the dashboard, without a browser.

use super::{PASSWORD, Proxy, Reply, api::send_api, program, run};
use serde_json::{Value, json};
use std::fs;

#[derive(Clone)]
pub struct Session {
    api_port: u16,
    dashboard: String,
    /// What the page keeps, and sends with every request.
    pub secret: String,
}

impl Session {
    /// Sends a request as a page of the dashboard would. A body of `null` sends none.
    pub async fn api(&self, method: &str, path: &str, body: &Value) -> Reply {
        let secret = format!("Bearer {}", self.secret);
        self.send(("authorization", &secret), method, path, body)
            .await
    }

    /// The same, but the secret comes as a cookie.
    pub async fn api_with_cookie(&self, method: &str, path: &str, body: &Value) -> Reply {
        let cookie = format!("__Host-session={0}; session={0}", self.secret);
        self.send(("cookie", &cookie), method, path, body).await
    }

    async fn send(&self, secret: (&str, &str), method: &str, path: &str, body: &Value) -> Reply {
        let headers = [("origin", &*self.dashboard), secret];
        let reply = send_api(self.api_port, &headers, method, path, body).await;
        // Only the answer to signing in has it.
        let repeated = !self.secret.is_empty() && reply.text.contains(&self.secret);
        assert!(!repeated, "{method} {path}: {reply:?}");
        reply
    }

    pub async fn sign_out(&self) -> Reply {
        self.api("DELETE", "/api/session", &Value::Null).await
    }

    /// Whether it still opens the dashboard.
    pub async fn works(&self) -> bool {
        let state = self.api("GET", "/api/state", &Value::Null).await;
        let works = state.message["state"] == "signed_in";
        // What needs a session says the same as the state.
        let reply = self.api("GET", "/api/profiles", &Value::Null).await;
        assert_eq!(reply.status != 401, works, "{state:?}, but {reply:?}");
        works
    }
}

impl Proxy {
    /// Sets the password on the first visit, and stays signed in.
    pub async fn signed_in(&self) -> Session {
        self.set_password(&self.code(), PASSWORD).await.unwrap()
    }

    pub async fn set_password(&self, code: &str, password: &str) -> Result<Session, Reply> {
        let body = json!({ "code": code, "password": password });
        self.enter("/api/password", &body).await
    }

    pub async fn sign_in(&self, password: &str) -> Result<Session, Reply> {
        self.enter("/api/session", &json!({ "password": password }))
            .await
    }

    /// Returns the answer if it's a refusal.
    async fn enter(&self, path: &str, body: &Value) -> Result<Session, Reply> {
        let dashboard = self.dashboard();
        let headers = [("origin", &*dashboard)];
        let reply = send_api(self.ports.api, &headers, "POST", path, body).await;
        if reply.status != 200 {
            return Err(reply);
        }
        let secret = reply.message["secret"].as_str().expect("no secret");
        // 32 random bytes.
        assert_eq!(secret.len(), 64, "{reply:?}");
        Ok(Session {
            api_port: self.ports.api,
            dashboard,
            secret: secret.to_owned(),
        })
    }

    /// Runs the command for a forgotten password, and returns the new code.
    pub fn reset_password(&self) -> String {
        let done = program("backend", &self.database, &self.folder)
            .arg("reset-password")
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
        let printed = String::from_utf8(done.stdout).unwrap();
        let code = printed.strip_prefix("The one-time code for the dashboard is ");
        code.unwrap().split_whitespace().next().unwrap().to_owned()
    }

    /// Whether this is true in the database now.
    pub fn holds(&self, condition: &str) -> bool {
        let question = format!("select 'it holds' where {condition}");
        run(&mut self.database.psql(&question)).contains("it holds")
    }

    /// Makes the backend believe that this much more time has passed, or less with a negative number.
    pub fn wait(&self, seconds: i64) {
        let clock = self.folder.join("clock");
        let already = fs::read_to_string(&clock).unwrap_or("0".into());
        let seconds = already.parse::<i64>().unwrap() + seconds;
        fs::write(clock, seconds.to_string()).unwrap();
    }
}
