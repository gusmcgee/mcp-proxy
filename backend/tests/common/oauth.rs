//! A small made-up app that signs in by itself. It's faster than a real one, and it can misbehave.

use super::*;
use url::{Url, form_urlencoded};

/// Where the browser would go back to the app. Nothing listens there.
pub const RETURNS_TO: &str = "http://127.0.0.1:9/callback";

/// An app that has registered itself.
pub struct SmallApp {
    pub id: String,
}

/// What it asks for on the approval page.
#[derive(Clone)]
pub struct Asking {
    pub query: String,
    /// Proves that whoever swaps the code is the app that asked.
    pub verifier: String,
}

/// What it gets for a code or a renewal.
#[derive(Clone, Debug)]
pub struct Tokens {
    pub access: String,
    pub renewal: String,
}

impl SmallApp {
    pub async fn register(proxy: &Proxy, name: &str) -> Self {
        let reply = proxy.register(&registration(name)).await;
        assert_eq!(reply.status, 201, "{reply:?}");
        let id = reply.message["client_id"].as_str().unwrap().to_owned();
        Self { id }
    }

    /// One that made up its ID, to say what registering refuses.
    pub fn forged(details: &Value) -> Self {
        Self {
            id: base64url(&details.to_string()),
        }
    }

    /// One that has signed in to the profile with this URL.
    pub async fn signed_in(proxy: &Proxy, me: &Session, name: &str, url: &str) -> (Self, Tokens) {
        let app = Self::register(proxy, name).await;
        let tokens = app.sign_in(proxy, me, url).await;
        (app, tokens)
    }

    pub async fn sign_in(&self, proxy: &Proxy, me: &Session, url: &str) -> Tokens {
        let asking = self.ask(url);
        let code = me.approve(&asking).await;
        let reply = self.swap(proxy, &code, &asking.verifier).await;
        Tokens::from(&reply)
    }

    /// A whole request for the profile with this URL.
    pub fn ask(&self, url: &str) -> Asking {
        let characters = std::iter::repeat_with(fastrand::alphanumeric);
        let verifier: String = characters.take(43).collect();
        let query = form(&[
            ("response_type", "code"),
            ("client_id", &self.id),
            ("redirect_uri", RETURNS_TO),
            ("state", "made-up-state"),
            ("code_challenge", &pkce_challenge(&verifier)),
            ("code_challenge_method", "S256"),
            ("resource", url),
        ]);
        Asking { query, verifier }
    }

    pub async fn swap(&self, proxy: &Proxy, code: &str, verifier: &str) -> Reply {
        let fields = [
            ("grant_type", "authorization_code"),
            ("client_id", &self.id),
            ("redirect_uri", RETURNS_TO),
            ("code", code),
            ("code_verifier", verifier),
        ];
        proxy.token(&fields).await
    }

    pub async fn renew(&self, proxy: &Proxy, tokens: &Tokens) -> Reply {
        let fields = [
            ("grant_type", "refresh_token"),
            ("client_id", &self.id),
            ("refresh_token", &tokens.renewal),
        ];
        proxy.token(&fields).await
    }
}

impl From<&Reply> for Tokens {
    fn from(reply: &Reply) -> Self {
        assert_eq!(reply.status, 200, "{reply:?}");
        let text = |name: &str| reply.message[name].as_str().unwrap().to_owned();
        Self {
            access: text("access_token"),
            renewal: text("refresh_token"),
        }
    }
}

impl Proxy {
    /// The URL of the profile with this ID.
    pub fn profile_url(&self, id: &str) -> String {
        format!("{}/p/{id}/mcp", self.ports.public())
    }

    pub async fn register(&self, details: &Value) -> Reply {
        self.post("/oauth/register", "application/json", details.to_string())
            .await
    }

    pub async fn revoke(&self, token: &str) -> Reply {
        let kind = "application/x-www-form-urlencoded";
        self.post("/oauth/revoke", kind, form(&[("token", token)]))
            .await
    }

    /// Asks for tokens with this form.
    pub async fn token(&self, fields: &[(&str, &str)]) -> Reply {
        let kind = "application/x-www-form-urlencoded";
        self.post("/oauth/token", kind, form(fields)).await
    }

    async fn post(&self, path: &str, kind: &str, body: String) -> Reply {
        let url = self.ports.public() + path;
        let request = CLIENT.post(url).header("content-type", kind).body(body);
        reply(request.send().await.unwrap()).await
    }

    /// Reads one of the addresses for apps.
    pub async fn read(&self, path: &str) -> Reply {
        let request = CLIENT.get(self.ports.public() + path);
        reply(request.send().await.unwrap()).await
    }
}

impl Session {
    /// What the approval page shows for this request.
    pub async fn asked(&self, asking: &Asking) -> Reply {
        let path = format!("/api/approval?{}", asking.query);
        self.api("GET", &path, &Value::Null).await
    }

    /// Approves a request under this name.
    pub async fn name(&self, asking: &Asking, name: &str) -> Reply {
        let body = json!({ "query": asking.query, "approve": true, "name": name });
        self.api("POST", "/api/approval", &body).await
    }

    /// Answers a request on the approval page, with the name that stands there. Returns where the browser goes.
    pub async fn answer(&self, asking: &Asking, approve: bool) -> Url {
        let name = &self.asked(asking).await.message["name"];
        let body = json!({ "query": asking.query, "approve": approve, "name": name });
        let reply = self.api("POST", "/api/approval", &body).await;
        assert_eq!(reply.status, 200, "{reply:?}");
        reply.message["go"].as_str().unwrap().parse().unwrap()
    }

    /// Approves a request, and returns the code that the app gets.
    pub async fn approve(&self, asking: &Asking) -> String {
        let back = self.answer(asking, true).await;
        assert!(back.as_str().starts_with(RETURNS_TO), "{back}");
        parameter(&back, "code").unwrap_or_else(|| panic!("no code in {back}"))
    }

    /// The apps of the profile with this ID, as the dashboard shows them.
    pub async fn apps(&self, id: &str) -> Vec<Value> {
        let reply = self.api("GET", "/api/profiles", &Value::Null).await;
        let profiles = reply.message.as_array().unwrap();
        let profile = profiles.iter().find(|profile| profile["id"] == id);
        profile.unwrap()["apps"].as_array().unwrap().clone()
    }
}

pub fn registration(name: &str) -> Value {
    json!({
        "client_name": name,
        "redirect_uris": [RETURNS_TO],
        "token_endpoint_auth_method": "none",
    })
}

/// Made with another tool than the backend's own code, so that a mistake there shows.
pub fn pkce_challenge(verifier: &str) -> String {
    shell(
        "printf %s \"$1\" | openssl dgst -sha256 -binary | openssl base64 -A | tr '+/' '-_' | tr -d =",
        verifier,
    )
}

fn base64url(text: &str) -> String {
    shell(
        "printf %s \"$1\" | openssl base64 -A | tr '+/' '-_' | tr -d =",
        text,
    )
}

fn shell(line: &str, input: &str) -> String {
    run(Command::new("sh").args(["-c", line, "sh", input]))
}

/// What this parameter of an address holds.
pub fn parameter(url: &Url, name: &str) -> Option<String> {
    let mut pairs = url.query_pairs();
    let (_, value) = pairs.find(|(key, _)| key == name)?;
    Some(value.into_owned())
}

/// These fields as a query or a form.
pub fn form(fields: &[(&str, &str)]) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish()
}

async fn reply(response: reqwest::Response) -> Reply {
    let status = response.status();
    let text = response.text().await.unwrap();
    Reply {
        status,
        message: serde_json::from_str(&text).unwrap_or_default(),
        text,
    }
}
