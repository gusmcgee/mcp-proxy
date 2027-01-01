use anyhow::Context;
use axum::{
    Router,
    body::{Body, HttpBody},
    extract::{Request, State},
    http::{self, HeaderMap, StatusCode, header::HOST},
    response::{IntoResponse, Response},
};
use futures_util::{StreamExt, stream::poll_fn};
use reqwest::{Client, ClientBuilder, redirect::Policy};
use std::{
    fs, io,
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::net::UnixListener;

pub const NO_CONNECTION: (&str, &str) = (
    "proxy-status",
    "mcp-trunk-forwarder; error=connection_refused",
);

const LOCALHOST: [&str; 3] = ["localhost", "127.0.0.1", "[::1]"];

const THIS_COMPUTER: [&str; 3] = ["127.0.0.1", "[::1]", "host.docker.internal"];

pub async fn run(socket: &Path) -> anyhow::Result<()> {
    serve(socket, client().build()?).await
}

async fn serve(socket: &Path, client: Client) -> anyhow::Result<()> {
    let listener = take(socket).with_context(|| format!("{} can't be used", socket.display()))?;
    axum::serve(listener, Router::new().fallback(pass_on).with_state(client)).await?;
    Ok(())
}

fn take(socket: &Path) -> io::Result<UnixListener> {
    match fs::remove_file(socket) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => UnixListener::bind(socket),
    }
}

fn client() -> ClientBuilder {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .pool_max_idle_per_host(0)
        .connect_timeout(Duration::from_secs(5))
}

async fn pass_on(State(client): State<Client>, request: Request) -> Response {
    let Some(port) = port_on_localhost(request.headers()) else {
        let refusal = "This only leads to localhost.";
        return (StatusCode::MISDIRECTED_REQUEST, refusal).into_response();
    };
    let (asked, body) = request.into_parts();
    let path = asked.uri.path_and_query().map_or("/", |path| path.as_str());
    let has_body = !body.is_end_stream();
    let unsent_body = Arc::new(Mutex::new(body.into_data_stream()));

    for computer in THIS_COMPUTER {
        let mut request = client
            .request(
                asked.method.clone(),
                format!("http://{computer}:{port}{path}"),
            )
            .headers(asked.headers.clone());
        if has_body {
            let body = unsent_body.clone();
            request = request.body(reqwest::Body::wrap_stream(poll_fn(move |context| {
                let mut body = body.lock().unwrap_or_else(PoisonError::into_inner);
                body.poll_next_unpin(context)
            })));
        }
        match request.send().await {
            Ok(answer) => return http::Response::from(answer).map(Body::new),
            Err(error) if error.is_connect() => {}
            Err(_) => {
                let lost = "The connection ended before an answer came.";
                return (StatusCode::GATEWAY_TIMEOUT, lost).into_response();
            }
        }
    }
    let refusal = "Nothing takes the connection.";
    (StatusCode::BAD_GATEWAY, [NO_CONNECTION], refusal).into_response()
}

fn port_on_localhost(headers: &HeaderMap) -> Option<u16> {
    let host = headers.get(HOST)?.to_str().ok()?.to_ascii_lowercase();
    let port = LOCALHOST.iter().find_map(|name| host.strip_prefix(name))?;
    if port.is_empty() {
        Some(80)
    } else {
        port.strip_prefix(':')?.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::post;
    use std::{
        env,
        net::{IpAddr, Ipv4Addr, Ipv6Addr, UdpSocket},
    };
    use tokio::{net::TcpListener, task::JoinHandle};

    fn own_address_in_the_network() -> IpAddr {
        let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
        socket.connect("192.0.2.1:9").unwrap();
        socket.local_addr().unwrap().ip()
    }

    async fn answer_on(address: IpAddr, port: u16) -> io::Result<(u16, JoinHandle<()>)> {
        let listener = TcpListener::bind((address, port)).await?;
        let port = listener.local_addr()?.port();
        let answer = async move |body: String| format!("{address} got {body}");
        let server = Router::new().route("/", post(answer));
        let running = tokio::spawn(async { axum::serve(listener, server).await.unwrap() });
        Ok((port, running))
    }

    #[tokio::test]
    async fn the_first_that_takes_the_connection_answers() {
        let around = own_address_in_the_network();
        let socket = env::temp_dir().join(format!("mcp-trunk-order-{:x}", fastrand::u64(..)));
        let client = client().resolve("host.docker.internal", (around, 0).into());
        let client = client.build().unwrap();
        let listens_at = socket.clone();
        let forwarder = tokio::spawn(async move { serve(&listens_at, client).await });
        while !socket.exists() {
            assert!(!forwarder.is_finished(), "{:?}", forwarder.await);
            tokio::task::yield_now().await;
        }

        let (port, first) = answer_on(Ipv4Addr::LOCALHOST.into(), 0).await.unwrap();
        let mut running = vec![(IpAddr::from(Ipv4Addr::LOCALHOST), first)];
        let second = IpAddr::from(Ipv6Addr::LOCALHOST);
        let has_ipv6 = TcpListener::bind((second, 0)).await.is_ok();
        for address in has_ipv6.then_some(second).into_iter().chain([around]) {
            running.push((address, answer_on(address, port).await.unwrap().1));
        }

        let app = Client::builder().unix_socket(&*socket).build().unwrap();
        let url = format!("http://localhost:{port}/");
        for (address, server) in running {
            let answer = app
                .post(&url)
                .body("it")
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            assert_eq!(answer, format!("{address} got it"));
            server.abort();
            assert!(server.await.unwrap_err().is_cancelled());
        }
        let nobody = app.post(&url).body("it").send().await.unwrap();
        assert_eq!(nobody.status(), StatusCode::BAD_GATEWAY);
        fs::remove_file(socket).unwrap();
    }
}
