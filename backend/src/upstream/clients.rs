use super::Failure;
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
    place_of: PlaceOf,
    servers: reqwest::Client,
    sign_ins_on_the_internet: reqwest::Client,
    sign_ins_at_home_too: reqwest::Client,
    sign_ins_on_its_own_host: reqwest::Client,
    localhost: Option<Localhost>,
}

struct Localhost {
    servers: reqwest::Client,
    sign_ins: reqwest::Client,
}

impl Clients {
    pub fn new(forwarder: Option<PathBuf>) -> anyhow::Result<Self> {
        let place_of: PlaceOf = Arc::new(|address| Place::of(address.ip()));
        Self::with_names(forwarder, look_up_here(), place_of)
    }

    fn with_names(
        forwarder: Option<PathBuf>,
        look_up: LookUp,
        place_of: PlaceOf,
    ) -> anyhow::Result<Self> {
        let names = |may_lead_to| NamesOfOtherMachines {
            look_up: look_up.clone(),
            place_of: place_of.clone(),
            may_lead_to,
            elsewhere: Elsewhere::Refused,
        };
        let only_on_the_internet = || names(|_, place| place == Place::Internet);
        let localhost = forwarder.map(|socket| {
            let client = |redirects| {
                let builder = named().unix_socket(&*socket).no_proxy();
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
            servers: client_with(
                names(|name, place| {
                    place != Place::Nowhere || PODMAN_GIVES_A_LINK_LOCAL_ADDRESS.contains(&name)
                }),
                Policy::custom(follow_on_same_server),
            )?,
            sign_ins_on_the_internet: client_with(only_on_the_internet(), Policy::none())?,
            sign_ins_at_home_too: client_with(
                names(|_, place| place != Place::Nowhere),
                Policy::none(),
            )?,
            sign_ins_on_its_own_host: client_with(
                NamesOfOtherMachines {
                    elsewhere: Elsewhere::LeftOut,
                    ..only_on_the_internet()
                },
                Policy::none(),
            )?,
            localhost: localhost.transpose()?,
            look_up,
            place_of,
        })
    }

    pub fn for_server(&self, url: &Url) -> Result<&reqwest::Client, Failure> {
        let number: Option<IpAddr> = match url.host() {
            Some(Host::Ipv4(number)) => Some(number.into()),
            Some(Host::Ipv6(number)) => Some(number.into()),
            _ => None,
        };
        match &self.localhost {
            Some(localhost) if is_localhost(url) && url.scheme() == "http" => {
                Ok(&localhost.servers)
            }
            _ if number.is_some_and(always_means_this_machine) => Err(Failure::LeadsToThisMachine),
            _ if number.is_some_and(|it| (self.place_of)((it, 0).into()) == Place::Nowhere) => {
                Err(Failure::LeadsNowhere)
            }
            _ => Ok(&self.servers),
        }
    }

    pub fn reach_localhost(&self) -> bool {
        self.localhost.is_some()
    }

    pub async fn failure_on_localhost(&self, url: &Url) -> Option<Failure> {
        let localhost = self.localhost.as_ref().filter(|_| is_localhost(url))?;
        let answer = match localhost.servers.head(url.clone()).send().await {
            Ok(answer) => answer,
            Err(error) => return error.is_connect().then_some(Failure::ForwarderGone),
        };
        let (name, value) = NO_CONNECTION;
        let is_silent = answer.headers().get(name).is_some_and(|it| it == value);
        let port = url.port_or_known_default().filter(|_| is_silent)?;
        Some(Failure::NothingOnLocalhost { port })
    }

    pub async fn for_sign_in(
        &self,
        server: &Url,
        answered_at_home: bool,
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
        let places = self.places(address).await;
        if places.contains(&Place::Nowhere) {
            Err(NotAllowed)
        } else if answered_at_home || is_localhost(server) {
            Ok(&self.sign_ins_at_home_too)
        } else if same_host && places.contains(&Place::Internet) {
            Ok(&self.sign_ins_on_its_own_host)
        } else if places.contains(&Place::HomeNetwork) {
            Err(NotAllowed)
        } else {
            Ok(&self.sign_ins_on_the_internet)
        }
    }

    pub async fn can_look_up(&self, address: &Url) -> bool {
        !self.places(address).await.is_empty()
    }

    pub fn is_at_home(&self, address: Option<SocketAddr>) -> bool {
        address.is_some_and(|address| (self.place_of)(address) == Place::HomeNetwork)
    }

    async fn places(&self, url: &Url) -> Vec<Place> {
        let name = match url.host() {
            Some(Host::Ipv4(number)) => return vec![(self.place_of)((number, 0).into())],
            Some(Host::Ipv6(number)) => return vec![(self.place_of)((number, 0).into())],
            Some(Host::Domain(name)) if !is_name_of_this_machine(name) => name,
            _ => return vec![Place::Nowhere],
        };
        let found = (self.look_up)(name.to_owned()).await.unwrap_or_default();
        found.into_iter().map(|it| (self.place_of)(it)).collect()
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

fn named() -> reqwest::ClientBuilder {
    reqwest::Client::builder().user_agent(concat!("mcp-trunk/", env!("CARGO_PKG_VERSION")))
}

fn client_with(names: NamesOfOtherMachines, redirects: Policy) -> anyhow::Result<reqwest::Client> {
    let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(default_provider()))
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()
        .context("the system's certificates can't be used")?
        .with_no_client_auth();
    tls.alpn_protocols = vec!["http/1.1".into()];
    tls.resumption = Resumption::disabled();
    let client = named()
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

type PlaceOf = Arc<dyn Fn(SocketAddr) -> Place + Send + Sync>;

// reqwest never asks a resolver about an address made of numbers.
struct NamesOfOtherMachines {
    look_up: LookUp,
    place_of: PlaceOf,
    may_lead_to: fn(&str, Place) -> bool,
    elsewhere: Elsewhere,
}

#[derive(Clone, Copy, PartialEq)]
enum Elsewhere {
    Refused,
    LeftOut,
}

impl Resolve for NamesOfOtherMachines {
    fn resolve(&self, name: Name) -> Resolving {
        if is_name_of_this_machine(name.as_str()) {
            return Box::pin(ready(Err(LeadsHere.into())));
        }
        let found = (self.look_up)(name.as_str().to_owned());
        let (may_lead_to, elsewhere) = (self.may_lead_to, self.elsewhere);
        let place_of = self.place_of.clone();
        Box::pin(async move {
            let mut found = found.await?;
            if found
                .iter()
                .any(|address| always_means_this_machine(address.ip()))
            {
                return Err(LeadsHere.into());
            }
            let before = found.len();
            found.retain(|address| may_lead_to(name.as_str(), place_of(*address)));
            let some_lead_elsewhere = found.len() < before;
            if some_lead_elsewhere && (found.is_empty() || elsewhere == Elsewhere::Refused) {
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

const PODMAN_GIVES_A_LINK_LOCAL_ADDRESS: [&str; 2] =
    ["host.docker.internal", "host.containers.internal"];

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
        formatter.write_str("the name leads to a place that isn't allowed here")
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
