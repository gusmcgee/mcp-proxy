use super::*;
use axum::{
    body::to_bytes,
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, Method, header::WWW_AUTHENTICATE},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    mem,
    sync::{Mutex, MutexGuard},
};

pub const ABOUT_SERVER: &str = "/.well-known/oauth-protected-resource";
pub const OAUTH: &str = "/.well-known/oauth-authorization-server";
pub const OPENID: &str = "/.well-known/openid-configuration";

pub struct Asked {
    pub method: Method,
    pub path: String,
    pub headers: HeaderMap,
    pub body: String,
}

type Page = (StatusCode, HeaderMap, String);

#[derive(Default)]
struct Site {
    pages: Mutex<HashMap<String, Page>>,
    asked: Mutex<Vec<Asked>>,
}

pub struct MadeUp {
    _forwarder: Forwarder,
    pub clients: Clients,
    pub here: String,
    pub mcp: String,
    salt: String,
    site: Arc<Site>,
}

impl MadeUp {
    pub async fn start() -> Self {
        let forwarder = Forwarder::start().await;
        let site = Arc::<Site>::default();
        let mut random = random();
        let salt: String = (0..8).map(|_| random.alphanumeric()).collect();
        let port = answers_on(
            "127.0.0.1",
            Router::new().fallback(answer).with_state(site.clone()),
        );
        let made_up = Self {
            clients: Clients::new(Some(forwarder.socket.clone())).unwrap(),
            here: format!("http://localhost:{}", port.await),
            mcp: format!("/mcp-{salt}"),
            salt,
            _forwarder: forwarder,
            site,
        };
        made_up.be_usual();
        made_up
    }

    pub fn be_usual(&self) {
        self.forget_everything();
        self.challenges(&["Bearer"]);
        self.says(&self.about(), &self.about_server());
        self.says(OAUTH, &self.about_sign_in());
    }

    pub fn forget_everything(&self) {
        self.pages().clear();
        self.asked();
    }

    pub fn about_server(&self) -> Value {
        json!({
            "resource": self.url(&self.mcp),
            "authorization_servers": [self.here],
            "scopes_supported": [self.own("read"), self.own("send")],
        })
    }

    pub fn about_sign_in(&self) -> Value {
        json!({
            "issuer": self.here,
            "authorization_endpoint": self.url("/authorize"),
            "token_endpoint": self.url("/token"),
            "registration_endpoint": self.url("/register"),
            "response_types_supported": ["code"],
            "code_challenge_methods_supported": ["S256"],
        })
    }

    pub fn own(&self, name: &str) -> String {
        format!("{name}-{}", self.salt)
    }

    pub fn key(&self, kind: &str) -> String {
        format!("made-up-key-{kind}-{}", self.salt)
    }

    pub fn about(&self) -> String {
        format!("{ABOUT_SERVER}{}", self.mcp)
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.here)
    }

    pub fn server(&self) -> Url {
        url(&self.url(&self.mcp))
    }

    pub fn says(&self, path: &str, page: &Value) {
        self.answers(path, 200, &page.to_string());
    }

    pub fn answers(&self, path: &str, status: u16, page: &str) {
        self.answers_with(path, status, &[], page);
    }

    pub fn answers_with(
        &self,
        path: &str,
        status: u16,
        headers: &[(HeaderName, &str)],
        page: &str,
    ) {
        let headers = headers
            .iter()
            .map(|(name, value)| (name.clone(), HeaderValue::from_str(value).unwrap()));
        let mut all = HeaderMap::new();
        for (name, value) in headers {
            all.append(name, value);
        }
        let page = (StatusCode::from_u16(status).unwrap(), all, page.to_owned());
        self.pages().insert(path.to_owned(), page);
    }

    pub fn challenges(&self, challenges: &[&str]) {
        let headers: Vec<_> = challenges
            .iter()
            .map(|one| (WWW_AUTHENTICATE, *one))
            .collect();
        self.answers_with(&self.mcp, 401, &headers, "");
    }

    pub fn is_gone(&self, path: &str) {
        self.pages().remove(path);
    }

    pub fn asked(&self) -> Vec<Asked> {
        mem::take(&mut self.site.asked.lock().unwrap())
    }

    pub fn looked_at(&self) -> Vec<String> {
        self.asked().into_iter().map(|asked| asked.path).collect()
    }

    pub async fn discover(&self) -> Result<Option<AuthServer>, Wrong> {
        discover(&self.clients, &self.server()).await
    }

    pub async fn found(&self) -> AuthServer {
        self.discover().await.unwrap().unwrap()
    }

    fn pages(&self) -> MutexGuard<'_, HashMap<String, Page>> {
        self.site.pages.lock().unwrap()
    }
}

async fn answer(State(site): State<Arc<Site>>, request: Request) -> Response {
    let (head, body) = request.into_parts();
    let path = head.uri.path_and_query().unwrap().to_string();
    let body = to_bytes(body, usize::MAX).await.unwrap();
    let page = site.pages.lock().unwrap().get(&path).cloned();
    site.asked.lock().unwrap().push(Asked {
        method: head.method,
        path,
        headers: head.headers,
        body: String::from_utf8(body.into()).unwrap(),
    });
    page.map_or(
        StatusCode::NOT_FOUND.into_response(),
        IntoResponse::into_response,
    )
}
