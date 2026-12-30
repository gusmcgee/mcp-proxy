use anyhow::Context;
use axum::http::StatusCode;
use reqwest::{
    dns::{Addrs, Name, Resolve, Resolving},
    redirect::{Action, Attempt, Policy},
};
use rustls::{client::Resumption, crypto::aws_lc_rs::default_provider};
use rustls_platform_verifier::BuilderVerifierExt;
use std::{
    error::Error,
    fmt,
    future::ready,
    io,
    net::{IpAddr, SocketAddr},
    sync::Arc,
};
use tokio::net::lookup_host;

pub fn client() -> anyhow::Result<reqwest::Client> {
    client_with(NamesOfOtherMachines(look_up))
}

fn client_with(names: impl Resolve + 'static) -> anyhow::Result<reqwest::Client> {
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()
        .context("the system's certificates can't be used")?
        .with_no_client_auth();
    tls.alpn_protocols = vec!["http/1.1".into()];
    tls.resumption = Resumption::disabled();
    let client = reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .pool_max_idle_per_host(0)
        // A web proxy looks names up itself, so reqwest wouldn't ask the resolver below.
        .no_proxy()
        .redirect(Policy::custom(follow_on_same_server))
        .dns_resolver(names)
        .build()?;
    Ok(client)
}

// reqwest never asks a resolver about an address made of numbers.
struct NamesOfOtherMachines<L>(L);

impl<L, F> Resolve for NamesOfOtherMachines<L>
where
    L: Fn(String) -> F + Send + Sync,
    F: Future<Output = io::Result<Vec<SocketAddr>>> + Send + 'static,
{
    fn resolve(&self, name: Name) -> Resolving {
        let without_dot = name.as_str().trim_end_matches('.').to_ascii_lowercase();
        // Not every system knows that names under `localhost` always mean this machine.
        if without_dot == "localhost" || without_dot.ends_with(".localhost") {
            return Box::pin(ready(Err(LeadsHere.into())));
        }
        let found = (self.0)(name.as_str().to_owned());
        Box::pin(async move {
            let found = found.await?;
            if found
                .iter()
                .any(|address| always_means_this_machine(address.ip()))
            {
                return Err(LeadsHere.into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

async fn look_up(name: String) -> io::Result<Vec<SocketAddr>> {
    Ok(lookup_host((name, 0)).await?.collect())
}

pub fn always_means_this_machine(address: IpAddr) -> bool {
    let address = address.to_canonical();
    address.is_loopback() || address.is_unspecified()
}

#[derive(Debug)]
pub(super) struct LeadsHere;

impl fmt::Display for LeadsHere {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("the name leads to this machine")
    }
}

impl Error for LeadsHere {}

fn follow_on_same_server(attempt: Attempt) -> Action {
    let keeps_message = [
        StatusCode::TEMPORARY_REDIRECT,
        StatusCode::PERMANENT_REDIRECT,
    ]
    .contains(&attempt.status());
    let so_far = attempt.previous();
    let same_server = so_far[0].origin() == attempt.url().origin();
    if keeps_message && same_server && so_far.len() <= 10 {
        attempt.follow()
    } else {
        attempt.stop()
    }
}

#[cfg(test)]
mod tests {
    use super::{super::failure::leads_here, *};
    use std::{
        net::{Ipv4Addr, UdpSocket},
        sync::atomic::{AtomicUsize, Ordering::SeqCst},
    };

    fn own_address_in_the_network() -> IpAddr {
        let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
        socket.connect("192.0.2.1:9").unwrap();
        socket.local_addr().unwrap().ip()
    }

    #[tokio::test]
    async fn a_name_cant_lead_to_localhost_later() {
        let outside = own_address_in_the_network();
        let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
        let url = format!(
            "http://machine.example.:{}",
            listener.local_addr().unwrap().port()
        );
        let connections = Arc::new(AtomicUsize::new(0));
        let seen = connections.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                seen.fetch_add(1, SeqCst);
                let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n";
                tokio::io::AsyncWriteExt::write_all(&mut stream, answer)
                    .await
                    .unwrap();
            }
        });

        let looked_up = AtomicUsize::new(0);
        let client = client_with(NamesOfOtherMachines(move |name| {
            assert_eq!(
                name, "machine.example.",
                "without its dot, it's another name"
            );
            let localhost = IpAddr::from(Ipv4Addr::LOCALHOST);
            let found = match looked_up.fetch_add(1, SeqCst) {
                0 => vec![outside],
                1 => vec![localhost],
                _ => vec![outside, localhost],
            };
            async move { Ok(found.into_iter().map(|ip| (ip, 0).into()).collect()) }
        }))
        .unwrap();

        assert!(client.get(&url).send().await.is_ok());
        for _ in 0..2 {
            let error = client.get(&url).send().await.unwrap_err();
            assert!(leads_here(&error), "{error:?}");
        }
        assert_eq!(connections.load(SeqCst), 1);
    }
}
