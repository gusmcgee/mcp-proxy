//! The proxy. `backend` runs it, and `backend health` says whether the one that runs here is all right.
#![cfg_attr(
    not(test),
    warn(
        clippy::unwrap_used,
        clippy::dbg_macro,
        clippy::print_stdout,
        clippy::let_underscore_must_use
    )
)]

use anyhow::{Context, bail, ensure};
use backend::{api::App, http, settings, settings::Settings, store::Store, upstream};
use std::{env, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::net::TcpListener;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{filter::Targets, prelude::*};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match env::args().nth(1).as_deref() {
        None => serve().await,
        Some("health") => health().await,
        Some(other) => bail!("{other:?} isn't a command. There's only `health`"),
    }
}

async fn serve() -> anyhow::Result<()> {
    let filter = Targets::new()
        .with_default(LevelFilter::WARN)
        .with_target("backend", LevelFilter::INFO)
        // It logs a server's whole URL when a connection fails, and a URL can hold a key.
        .with_target("rmcp", LevelFilter::OFF);
    let lines = tracing_subscriber::fmt::layer().with_ansi(false);
    tracing_subscriber::registry()
        .with(lines)
        .with(filter)
        .init();

    let listen = settings::listen()?;
    let store = Store::open(&Settings::read()?).await?;
    let client = upstream::client()?;
    let router = http::router(Arc::new(App { store, client }));
    let listener = TcpListener::bind(listen)
        .await
        .with_context(|| format!("{listen} can't be used"))?;
    tracing::info!("listening on {}", listener.local_addr()?);
    axum::serve(listener, router).await?;
    Ok(())
}

async fn health() -> anyhow::Result<()> {
    let port = settings::listen()?.port();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()?;
    let url = format!("http://{}:{port}/health", Ipv4Addr::LOCALHOST);
    let status = client.get(url).send().await?.status();
    ensure!(status.is_success(), "the backend answers {status}");
    Ok(())
}
