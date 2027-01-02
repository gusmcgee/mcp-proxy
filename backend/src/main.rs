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
use backend::{
    access,
    api::{self, App, password, password::Password},
    calls::Calls,
    forward, http, sessions,
    settings::{self, Addresses, Settings},
    signin::access::ServerAccess,
    signin::flow::SignIns,
    store::Store,
    tools::ToolLists,
    upstream::{Clients, KeptConnections},
};
use std::{
    env,
    io::{self, Write},
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{
    join,
    net::TcpListener,
    select,
    signal::unix::{SignalKind, signal},
    time::interval,
};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{filter::Targets, prelude::*};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match env::args().nth(1).as_deref() {
        None => serve().await,
        Some("health") => health().await,
        Some("reset-password") => reset_password().await,
        Some("forward") => {
            let socket = settings::localhost_socket().context("LOCALHOST_SOCKET isn't set")?;
            forward::run(&socket).await
        }
        Some(other) => {
            bail!(
                "{other:?} isn't a command. `backend` runs the proxy, `backend health` says whether the one that runs \
                 here works, `backend reset-password` prints a code that sets a new password for the dashboard, and \
                 `backend forward` passes requests on to this computer's localhost"
            )
        }
    }
}

async fn serve() -> anyhow::Result<()> {
    let filter = Targets::new()
        .with_default(LevelFilter::WARN)
        .with_target("backend", LevelFilter::INFO)
        // rmcp logs a server's whole URL when a connection fails, and a URL can hold a key.
        .with_target("rmcp", LevelFilter::OFF);
    let lines = tracing_subscriber::fmt::layer().with_ansi(false);
    tracing_subscriber::registry()
        .with(lines)
        .with(filter)
        .init();

    let listen = settings::listen("LISTEN")?;
    let listen_dashboard = settings::listen("LISTEN_DASHBOARD")?;
    let addresses = Addresses::read()?;
    let store = Store::open(&Settings::read()?).await?;
    let apps = bind(listen).await?;
    let dashboard = bind(listen_dashboard).await?;
    let app = Arc::new(App {
        clients: Clients::new(settings::localhost_socket())?,
        password: Password::start(&store).await?,
        calls: Calls::start(store.clone()).await?,
        addresses,
        store,
        lists: ToolLists::default(),
        sign_ins: SignIns::default(),
        access: ServerAccess::default(),
        kept: KeptConnections::default(),
    });
    tokio::spawn(delete_expired_every_day(app.clone()));
    tokio::spawn(close_unused_connections(app.clone()));
    tracing::info!(
        "listening on {} for apps, and on {} for the dashboard",
        apps.local_addr()?,
        dashboard.local_addr()?
    );
    let mut stop = signal(SignalKind::terminate())?;
    let served = async {
        tokio::try_join!(
            axum::serve(apps, http::router(app.clone())).into_future(),
            axum::serve(dashboard, api::router(app.clone())).into_future(),
        )
    };
    select! {
        ended = served => { ended?; }
        _ = stop.recv() => {}
    }
    join!(app.access.finish_and_stop(), app.calls.finish());
    Ok(())
}

async fn bind(address: SocketAddr) -> anyhow::Result<TcpListener> {
    TcpListener::bind(address)
        .await
        .with_context(|| format!("{address} can't be used"))
}

async fn delete_expired_every_day(app: Arc<App>) {
    let mut days = interval(Duration::from_secs(24 * 60 * 60));
    loop {
        days.tick().await;
        for (what, done) in [
            ("access of apps", access::tidy(&app).await),
            ("sessions of apps", sessions::tidy(&app).await),
            ("sessions on the dashboard", password::tidy(&app).await),
        ] {
            if let Err(error) = done {
                tracing::error!("Expired {what} can't be deleted: {error:#}");
            }
        }
    }
}

async fn close_unused_connections(app: Arc<App>) {
    let mut pauses = interval(Duration::from_secs(10));
    loop {
        pauses.tick().await;
        if let Err(error) = app.kept.close_unused(&app.store).await {
            tracing::error!("Unused connections to servers can't be closed: {error:#}");
        }
    }
}

async fn reset_password() -> anyhow::Result<()> {
    let store = Store::open(&Settings::read()?).await?;
    writeln!(io::stdout(), "{}", password::reset(&store).await?)?;
    Ok(())
}

async fn health() -> anyhow::Result<()> {
    let port = settings::listen("LISTEN")?.port();
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()?;
    let url = format!("http://{}:{port}/health", Ipv4Addr::LOCALHOST);
    let status = client.get(url).send().await?.status();
    ensure!(status.is_success(), "the backend answers {status}");
    Ok(())
}
