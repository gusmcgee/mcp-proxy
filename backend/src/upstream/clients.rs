use crate::forward::NO_CONNECTION;
use anyhow::Context;
use axum::http::StatusCode;
use futures_util::future::BoxFuture;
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
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    path::PathBuf,
    sync::Arc,
};
use tokio::net::lookup_host;
use url::{Host, Url};

pub struct Clients {
    look_up: LookUp,
    servers: reqwest::Client,
    sign_ins_on_the_internet: reqwest::Client,
    sign_ins_at_home_too: reqwest::Client,
    localhost: Option<Localhost>,
}

struct Localhost {
    servers: reqwest::Client,
    sign_ins: reqwest::Client,
}

impl Clients {
    pub fn new(forwarder: Option<PathBuf>) -> anyhow::Result<Self> {
        Self::with_names(forwarder, look_up_here())
    }

    fn with_names(forwarder: Option<PathBuf>, look_up: LookUp) -> anyhow::Result<Self> {
        let client = |may_lead_to, redirects| {
            let look_up = look_up.clone();
            client_with(
                NamesOfOtherMachines {
                    look_up,
                    may_lead_to,
                },
                redirects,
            )
        };
        let localhost = forwarder.map(|socket| {
            let client = |redirects| {
                let builder = reqwest::Client::builder().unix_socket(&*socket);
                builder
                    .pool_max_idle_per_host(0)
                    .redirect(redirects)
                    .build()
            };
            anyhow::Ok(Localhost {
                servers: client(Policy::custom(follow_on_same_server))?,
                sign_ins: client(Policy::none())?,
            })
        });
        Ok(Self {
            servers: client(|_| true, Policy::custom(follow_on_same_server))?,
            sign_ins_on_the_internet: client(|place| place == Place::Internet, Policy::none())?,
            sign_ins_at_home_too: client(|place| place != Place::Nowhere, Policy::none())?,
            localhost: localhost.transpose()?,
            look_up,
        })
    }

    pub fn for_server(&self, url: &Url) -> Result<&reqwest::Client, LeadsHere> {
        let number = match url.host() {
            Some(Host::Ipv4(number)) => Some(number.into()),
            Some(Host::Ipv6(number)) => Some(number.into()),
            _ => None,
        };
        match &self.localhost {
            Some(localhost) if is_localhost(url) && url.scheme() == "http" => {
                Ok(&localhost.servers)
            }
            _ if number.is_some_and(always_means_this_machine) => Err(LeadsHere),
            _ => Ok(&self.servers),
        }
    }

    pub fn reach_localhost(&self) -> bool {
        self.localhost.is_some()
    }

    pub async fn silent_port_on_localhost(&self, url: &Url) -> Option<u16> {
        let localhost = self.localhost.as_ref().filter(|_| is_localhost(url))?;
        let answer = localhost.servers.head(url.clone()).send().await.ok()?;
        let (name, value) = NO_CONNECTION;
        let is_silent = answer.headers().get(name).is_some_and(|it| it == value);
        is_silent.then(|| url.port_or_known_default()).flatten()
    }

    pub async fn for_sign_in(
        &self,
        server: &Url,
        address: &Url,
    ) -> Result<&reqwest::Client, NotAllowed> {
        let same_host = address.host().is_some() && address.host() == server.host();
        let both_on_localhost = is_localhost(server) && is_localhost(address);
        match address.scheme() {
            "https" => {}
            "http" if server.scheme() == "http" && both_on_localhost => {
                let localhost = self.localhost.as_ref().ok_or(NotAllowed)?;
                return Ok(&localhost.sign_ins);
            }
            "http" if server.scheme() == "http" && same_host => {}
            _ => return Err(NotAllowed),
        }
        let in_same_network = same_host || is_localhost(server) || {
            let places = self.places(server).await;
            !places.is_empty() && places.iter().all(|place| *place == Place::HomeNetwork)
        };
        let places = self.places(address).await;
        if places.contains(&Place::Nowhere) {
            Err(NotAllowed)
        } else if in_same_network {
            Ok(&self.sign_ins_at_home_too)
        } else if places.contains(&Place::HomeNetwork) {
            Err(NotAllowed)
        } else {
            Ok(&self.sign_ins_on_the_internet)
        }
    }

    pub async fn can_look_up(&self, address: &Url) -> bool {
        !self.places(address).await.is_empty()
    }

    async fn places(&self, url: &Url) -> Vec<Place> {
        let name = match url.host() {
            Some(Host::Ipv4(number)) => return vec![Place::of(number.into())],
            Some(Host::Ipv6(number)) => return vec![Place::of(number.into())],
            Some(Host::Domain(name)) if !is_name_of_this_machine(name) => name,
            _ => return vec![Place::Nowhere],
        };
        let found = (self.look_up)(name.to_owned()).await.unwrap_or_default();
        found
            .iter()
            .map(|address| Place::of(address.ip()))
            .collect()
    }
}

pub fn is_localhost(url: &Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Internet,
    HomeNetwork,
    Nowhere,
}

impl Place {
    fn of(address: IpAddr) -> Self {
        let number = match address {
            IpAddr::V4(number) => number,
            IpAddr::V6(number) => match ipv4_inside(number) {
                Some(inside) => inside,
                None => return Self::of_ipv6(number),
            },
        };
        let [first, second, ..] = number.octets();
        if number.is_loopback()
            || number.is_link_local()
            || number.is_multicast()
            || first == 0
            || first >= 240
        {
            Self::Nowhere
        } else if number.is_private()
            || (first == 100 && (64..128).contains(&second))
            || (first == 198 && (18..20).contains(&second))
        {
            Self::HomeNetwork
        } else {
            Self::Internet
        }
    }

    fn of_ipv6(number: Ipv6Addr) -> Self {
        let is_teredo = number.segments()[..2] == [0x2001, 0];
        let is_nat64_of_the_own_network = number.segments()[..3] == [0x64, 0xff9b, 1];
        if number.is_unicast_link_local()
            || number.is_multicast()
            || is_teredo
            || is_nat64_of_the_own_network
        {
            Self::Nowhere
        } else if number.is_unique_local() {
            Self::HomeNetwork
        } else {
            Self::Internet
        }
    }
}

fn ipv4_inside(number: Ipv6Addr) -> Option<Ipv4Addr> {
    let [a, b, c, d, e, f, g, h] = number.segments();
    let (high, low) = match [a, b, c, d, e, f] {
        [0, 0, 0, 0, 0, 0 | 0xffff] | [0x64, 0xff9b, 0, 0, 0, 0] => (g, h),
        [0x2002, ..] => (b, c),
        _ => return None,
    };
    Some(((u32::from(high) << 16) | u32::from(low)).into())
}

fn client_with(names: NamesOfOtherMachines, redirects: Policy) -> anyhow::Result<reqwest::Client> {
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
        .redirect(redirects)
        .dns_resolver(names)
        .build()?;
    Ok(client)
}

type LookUp = Arc<dyn Fn(String) -> BoxFuture<'static, io::Result<Vec<SocketAddr>>> + Send + Sync>;

// reqwest never asks a resolver about an address made of numbers.
struct NamesOfOtherMachines {
    look_up: LookUp,
    may_lead_to: fn(Place) -> bool,
}

impl Resolve for NamesOfOtherMachines {
    fn resolve(&self, name: Name) -> Resolving {
        if is_name_of_this_machine(name.as_str()) {
            return Box::pin(ready(Err(LeadsHere.into())));
        }
        let found = (self.look_up)(name.as_str().to_owned());
        let may_lead_to = self.may_lead_to;
        Box::pin(async move {
            let found = found.await?;
            if found
                .iter()
                .any(|address| always_means_this_machine(address.ip()))
            {
                return Err(LeadsHere.into());
            }
            if !found
                .iter()
                .all(|address| may_lead_to(Place::of(address.ip())))
            {
                return Err(NotAllowed.into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

// Not every system knows that names under `localhost` always mean this machine.
fn is_name_of_this_machine(name: &str) -> bool {
    let without_dot = name.trim_end_matches('.').to_ascii_lowercase();
    without_dot == "localhost" || without_dot.ends_with(".localhost")
}

fn look_up_here() -> LookUp {
    Arc::new(|name| Box::pin(async move { Ok(lookup_host((name, 0)).await?.collect()) }))
}

fn always_means_this_machine(address: IpAddr) -> bool {
    let address = address.to_canonical();
    address.is_loopback() || address.is_unspecified()
}

#[derive(Debug)]
pub struct NotAllowed;

impl fmt::Display for NotAllowed {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a server's sign-in may not lead there")
    }
}

impl Error for NotAllowed {}

#[derive(Debug)]
pub struct LeadsHere;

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
mod tests;
