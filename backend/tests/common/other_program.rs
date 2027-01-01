use super::Proxy;
use axum::{
    Router,
    extract::State,
    http::{
        HeaderMap,
        header::{CONNECTION, CONTENT_LENGTH, HOST},
    },
    response::Html,
};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

pub const TRIED: &str = "That was all.";

type Heard = Arc<Mutex<Vec<HeaderMap>>>;

pub struct OtherProgram {
    pub url: String,
    heard: Heard,
}

impl OtherProgram {
    pub async fn start(proxy: &Proxy) -> Self {
        let page = r#"<!doctype html><body><script type="module">
            const profiles = "DASHBOARD/api/profiles";
            const body = JSON.stringify({ name: "Theirs", logins: [] });
            const headers = { "content-type": "application/json" };
            for (const request of [
                {},
                { mode: "no-cors" },
                { method: "POST", headers, body },
                { method: "POST", mode: "no-cors", body },
            ]) {
                const answer = await fetch(profiles, { credentials: "include", ...request }).catch(() => null);
                document.body.append((await answer?.text()) ?? "");
            }
            document.body.append("TRIED");
        </script>"#;
        let page = page
            .replace("DASHBOARD", &proxy.dashboard())
            .replace("TRIED", TRIED);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let heard = Heard::default();
        let router = Router::new()
            .fallback(async |State(heard): State<Heard>, headers: HeaderMap| {
                heard.lock().unwrap().push(headers);
                Html(page)
            })
            .with_state(Arc::clone(&heard));
        tokio::spawn(async { axum::serve(listener, router).await });
        Self {
            url: format!("http://localhost:{port}/"),
            heard,
        }
    }

    pub fn heard(&self) -> Vec<HeaderMap> {
        let mut heard = self.heard.lock().unwrap().clone();
        for headers in &mut heard {
            for name in [HOST, CONNECTION, CONTENT_LENGTH] {
                headers.remove(name);
            }
        }
        heard
    }
}
