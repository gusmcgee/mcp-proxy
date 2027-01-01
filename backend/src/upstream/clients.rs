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

pub fn client() -> anyhow::Result<reqwest::Client> {
    let names = NamesOfOtherMachines {
        look_up: look_up_here(),
        may_lead_to: |_| true,
    };
    client_with(names, Policy::custom(follow_on_same_server))
}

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

    pub fn for_server(&self, url: &Url) -> &reqwest::Client {
        match &self.localhost {
            Some(localhost) if is_localhost(url) => &localhost.servers,
            _ => &self.servers,
        }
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

fn is_localhost(url: &Url) -> bool {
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

pub fn always_means_this_machine(address: IpAddr) -> bool {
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
    use futures_util::future::join_all;
    use std::{
        env,
        net::UdpSocket,
        sync::atomic::{AtomicUsize, Ordering::SeqCst},
        time::Duration,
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
        let look_up: LookUp = Arc::new(move |name| {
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
            Box::pin(ready(Ok(found
                .into_iter()
                .map(|ip| (ip, 0).into())
                .collect())))
        });
        let names = NamesOfOtherMachines {
            look_up,
            may_lead_to: |_| true,
        };
        let client = client_with(names, Policy::none()).unwrap();

        assert!(client.get(&url).send().await.is_ok());
        for _ in 0..2 {
            let error = client.get(&url).send().await.unwrap_err();
            assert!(leads_here(&error), "{error:?}");
        }
        assert_eq!(connections.load(SeqCst), 1);
    }

    fn names(known: &'static [(&str, &[&str])]) -> LookUp {
        Arc::new(move |name| {
            let found = known.iter().find(|(known, _)| *known == name);
            let found = found.ok_or(io::ErrorKind::NotFound.into());
            let addresses = |(_, numbers): &(&str, &[&str])| {
                numbers
                    .iter()
                    .map(|number| (number.parse::<IpAddr>().unwrap(), 0).into())
                    .collect()
            };
            Box::pin(ready(found.map(addresses)))
        })
    }

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[tokio::test]
    async fn a_server_only_leads_where_it_may_to_sign_in() {
        let names = names(&[
            ("mcp.example", &["203.0.113.1"]),
            ("sign-in.example", &["203.0.113.2", "2001:db8::2"]),
            ("inside.example", &["10.0.0.1"]),
            ("partly-inside.example", &["203.0.113.3", "10.0.0.1"]),
            ("metadata.example", &["169.254.169.254"]),
            (
                "partly-metadata.example",
                &["203.0.113.3", "169.254.169.254"],
            ),
            ("this-machine.example", &["127.0.0.1"]),
            ("mcp.home.example", &["192.168.1.5"]),
            ("sign-in.home.example", &["192.168.1.6", "fd00::6"]),
        ]);
        let socket = PathBuf::from("/never-used");
        let clients = Clients::with_names(Some(socket), names.clone()).unwrap();
        let allows = async |server: &str, address: &str| {
            clients
                .for_sign_in(&url(server), &url(address))
                .await
                .is_ok()
        };
        let on_the_internet = ["https://mcp.example/mcp", "https://203.0.113.1/mcp"];
        let at_home = [
            "https://mcp.home.example/mcp",
            "http://192.168.1.5:8000/mcp",
            "http://[fd00::5]:8000/mcp",
            "http://localhost:8000/mcp",
        ];

        for server in on_the_internet.iter().chain(&at_home) {
            for address in [
                server,
                "https://sign-in.example:8443/authorize",
                "https://doesnt-exist.example/",
            ] {
                assert!(allows(server, address).await, "{server} to {address}");
            }
            for address in [
                "http://sign-in.example/",
                "https://metadata.example/",
                "https://partly-metadata.example/",
                "https://this-machine.example/",
                "https://notes.localhost/",
                "https://localhost./",
                "https://localhost/",
                "https://169.254.169.254/",
                "https://127.0.0.1/",
                "https://127.8.9.1/",
                "https://2130706433/",
                "https://0.0.0.0/",
                "https://[::1]/",
                "https://[::ffff:127.0.0.1]/",
                "http://0.0.0.0:9000/",
                "http://127.8.9.1:9000/",
                "http://notes.localhost:9000/",
                "javascript:alert(1)",
                "file:///etc/passwd",
                "data:text/html,hello",
                "ftp://mcp.example/",
            ] {
                assert!(!allows(server, address).await, "{server} to {address}");
            }
            for address in [
                "https://inside.example/",
                "https://partly-inside.example/",
                "https://sign-in.home.example/",
                "https://192.168.1.6/",
                "https://100.64.0.1/",
                "https://[fd00::6]/",
            ] {
                let allowed = at_home.contains(server);
                let found = allows(server, address).await;
                assert_eq!(found, allowed, "{server} to {address}");
            }
        }

        for (server, address, allowed) in [
            ("http://mcp.example/mcp", "http://MCP.example:9000/", true),
            (
                "http://mcp.example/mcp",
                "http://mcp.example.evil.example/",
                false,
            ),
            (
                "http://mcp.example/mcp",
                "http://mcp.example@sign-in.example/",
                false,
            ),
            ("https://mcp.example/mcp", "http://mcp.example/", false),
            ("http://192.168.1.5/mcp", "http://192.168.1.5:9000/", true),
            ("http://192.168.1.5/mcp", "http://192.168.1.6/", false),
            ("http://localhost:8000/mcp", "http://localhost:9000/", true),
            ("http://localhost:8000/mcp", "http://127.0.0.1:9000/", true),
            ("http://127.0.0.1:8000/mcp", "http://[::1]:9000/", true),
            ("http://[::1]:8000/mcp", "http://localhost/", true),
            ("https://localhost:8000/mcp", "http://localhost/", false),
            ("http://mcp.example/mcp", "http://localhost:9000/", false),
            ("http://mcp.home.example/mcp", "http://127.0.0.1/", false),
            (
                "https://doesnt-exist.example/",
                "https://192.168.1.6/",
                false,
            ),
            (
                "https://partly-inside.example/mcp",
                "https://partly-inside.example/authorize",
                true,
            ),
            (
                "https://partly-inside.example/",
                "https://192.168.1.6/",
                false,
            ),
        ] {
            assert_eq!(
                allows(server, address).await,
                allowed,
                "{server} to {address}"
            );
        }

        let without_localhost = Clients::with_names(None, names).unwrap();
        let localhost = url("http://localhost:9000/");
        let found = without_localhost.for_sign_in(&localhost, &localhost);
        assert!(found.await.is_err());
    }

    fn some_of_each(starts: &[(&str, Option<Place>)], end: u128) -> Vec<(u128, Place)> {
        let seed = env::var("TEST_SEED").map_or(1, |seed| seed.parse().unwrap());
        println!("TEST_SEED={seed}");
        let mut random = fastrand::Rng::with_seed(seed);
        let first = |start: &str| u128::from(start.parse::<Ipv6Addr>().unwrap());
        let lasts = starts[1..].iter().map(|(next, _)| first(next) - 1);
        let mut all = Vec::new();
        for ((start, place), last) in starts.iter().zip(lasts.chain([end])) {
            let some = (0..50).map(|_| random.u128(first(start)..=last));
            let numbers = [first(start), last].into_iter().chain(some);
            all.extend(numbers.filter_map(|number| Some((number, (*place)?))));
        }
        all
    }

    #[test]
    fn every_address_has_its_place() {
        use Place::{HomeNetwork, Internet, Nowhere};
        let starts = [
            ("::0.0.0.0", Some(Nowhere)),
            ("::1.0.0.0", Some(Internet)),
            ("::10.0.0.0", Some(HomeNetwork)),
            ("::11.0.0.0", Some(Internet)),
            ("::100.64.0.0", Some(HomeNetwork)),
            ("::100.128.0.0", Some(Internet)),
            ("::127.0.0.0", Some(Nowhere)),
            ("::128.0.0.0", Some(Internet)),
            ("::169.254.0.0", Some(Nowhere)),
            ("::169.255.0.0", Some(Internet)),
            ("::172.16.0.0", Some(HomeNetwork)),
            ("::172.32.0.0", Some(Internet)),
            ("::192.168.0.0", Some(HomeNetwork)),
            ("::192.169.0.0", Some(Internet)),
            ("::198.18.0.0", Some(HomeNetwork)),
            ("::198.20.0.0", Some(Internet)),
            ("::224.0.0.0", Some(Nowhere)),
        ];
        for (number, place) in some_of_each(&starts, u32::MAX.into()) {
            let [high, low] = [number >> 16, number & 0xffff];
            for form in [
                Ipv4Addr::from(u32::try_from(number).unwrap()).to_string(),
                format!("::{high:x}:{low:x}"),
                format!("::ffff:{high:x}:{low:x}"),
                format!("64:ff9b::{high:x}:{low:x}"),
                format!("2002:{high:x}:{low:x}::1"),
            ] {
                assert_eq!(Place::of(form.parse().unwrap()), place, "{form}");
            }
        }

        let holds_ipv4 = None;
        let starts = [
            ("::", holds_ipv4),
            ("::1:0:0", Some(Internet)),
            ("::ffff:0:0", holds_ipv4),
            ("::1:0:0:0", Some(Internet)),
            ("64:ff9b::", holds_ipv4),
            ("64:ff9b::1:0:0", Some(Internet)),
            ("64:ff9b:1::", Some(Nowhere)),
            ("64:ff9b:2::", Some(Internet)),
            ("2001::", Some(Nowhere)),
            ("2001:1::", Some(Internet)),
            ("2002::", holds_ipv4),
            ("2003::", Some(Internet)),
            ("fc00::", Some(HomeNetwork)),
            ("fe00::", Some(Internet)),
            ("fe80::", Some(Nowhere)),
            ("fec0::", Some(Internet)),
            ("ff00::", Some(Nowhere)),
        ];
        for (number, place) in some_of_each(&starts, u128::MAX) {
            let address = Ipv6Addr::from(number);
            assert_eq!(Place::of(address.into()), place, "{address}");
        }
    }

    async fn is_refused_when_connecting(server: &str, leads_to_by_then: &[&str]) -> bool {
        let numbers = |numbers: &[&str]| -> Vec<SocketAddr> {
            let number = |number: &&str| (number.parse::<IpAddr>().unwrap(), 0).into();
            numbers.iter().map(number).collect()
        };
        let at_the_check = numbers(&["203.0.113.2"]);
        let by_then = numbers(leads_to_by_then);
        let looked_up = AtomicUsize::new(0);
        let look_up: LookUp = Arc::new(move |name| {
            assert_eq!(name, "sign-in.example");
            let found = match looked_up.fetch_add(1, SeqCst) {
                0 => &at_the_check,
                _ => &by_then,
            };
            Box::pin(ready(Ok(found.clone())))
        });
        let clients = Clients::with_names(None, look_up).unwrap();
        let address = url("https://sign-in.example/");
        let client = clients.for_sign_in(&url(server), &address).await.unwrap();
        let request = client.get(address).timeout(Duration::from_secs(2));
        format!("{:?}", request.send().await).contains("NotAllowed")
    }

    #[tokio::test]
    async fn where_a_name_leads_is_checked_again_when_connecting() {
        let on_the_internet = "https://203.0.113.1/mcp";
        let at_home = "http://192.168.1.5/mcp";
        let cases: [(_, &[&str], _); 8] = [
            (on_the_internet, &["203.0.113.2"], false),
            (on_the_internet, &["10.0.0.1"], true),
            (on_the_internet, &["203.0.113.2", "10.0.0.1"], true),
            (on_the_internet, &["169.254.169.254"], true),
            (at_home, &["203.0.113.2"], false),
            (at_home, &["10.0.0.1"], false),
            (at_home, &["169.254.169.254"], true),
            (at_home, &["10.0.0.1", "169.254.169.254"], true),
        ];
        join_all(cases.map(async |(server, leads_to, refused)| {
            let found = is_refused_when_connecting(server, leads_to).await;
            assert_eq!(found, refused, "{server} to {leads_to:?}");
        }))
        .await;
    }
}
