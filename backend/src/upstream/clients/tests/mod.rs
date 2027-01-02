mod moving;
mod nowhere;

use super::{super::failure::leads_here, *};
use axum::{Router, http::HeaderMap};
use futures_util::future::join_all;
use std::{
    env, fs,
    net::UdpSocket,
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
    time::Duration,
};

fn own_address_in_the_network() -> IpAddr {
    let socket = UdpSocket::bind("0.0.0.0:0").unwrap();
    socket.connect("192.0.2.1:9").unwrap();
    socket.local_addr().unwrap().ip()
}

fn by_number() -> PlaceOf {
    Arc::new(|address| Place::of(address.ip()))
}

#[tokio::test]
async fn every_request_says_which_program_sends_it() {
    let echo = Router::new().fallback(async |headers: HeaderMap| {
        let said = headers.get_all("user-agent").iter();
        let said: Vec<_> = said.map(|it| it.to_str().unwrap()).collect();
        said.join(" and ")
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/", listener.local_addr().unwrap());
    let socket = env::temp_dir().join(format!("mcp-trunk-name-{:x}", fastrand::u64(..)));
    let forwarder = tokio::net::UnixListener::bind(&socket).unwrap();
    tokio::spawn(axum::serve(listener, echo.clone()).into_future());
    tokio::spawn(axum::serve(forwarder, echo).into_future());

    let Clients {
        look_up: _,
        place_of: _,
        servers,
        sign_ins_on_the_internet,
        sign_ins_at_home_too,
        sign_ins_on_its_own_host,
        localhost,
    } = Clients::new(Some(socket.clone())).unwrap();
    let localhost = localhost.unwrap();
    for (which, client) in [
        ("servers", servers),
        ("sign-ins on the internet", sign_ins_on_the_internet),
        ("sign-ins at home too", sign_ins_at_home_too),
        ("sign-ins on its own host", sign_ins_on_its_own_host),
        ("servers on localhost", localhost.servers),
        ("sign-ins on localhost", localhost.sign_ins),
    ] {
        let answer = client.get(&address).send().await.unwrap();
        let said = answer.text().await.unwrap();
        let expected = format!("mcp-trunk/{}", env!("CARGO_PKG_VERSION"));
        assert_eq!(said, expected, "{which}");
    }
    fs::remove_file(socket).unwrap();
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
        place_of: by_number(),
        may_lead_to: |_, _| true,
        elsewhere: Elsewhere::Refused,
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
        ("host.docker.internal", &["169.254.1.2"]),
        ("mcp.home.example", &["192.168.1.5"]),
        ("sign-in.home.example", &["192.168.1.6", "fd00::6"]),
    ]);
    let socket = PathBuf::from("/never-used");
    let clients = Clients::with_names(Some(socket), names.clone(), by_number()).unwrap();
    let allows = async |server: &str, address: &str| {
        let (server, address) = (url(server), url(address));
        let answered_at_home =
            ["mcp.home.example", "192.168.1.5", "[fd00::5]"].contains(&server.host_str().unwrap());
        let found = clients.for_sign_in(&server, answered_at_home, &address);
        found.await.is_ok()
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
            "https://host.docker.internal/",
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
        ("http://inside.example/", "http://inside.example/", false),
    ] {
        assert_eq!(
            allows(server, address).await,
            allowed,
            "{server} to {address}"
        );
    }

    let without_localhost = Clients::with_names(None, names, by_number()).unwrap();
    let localhost = url("http://localhost:9000/");
    let found = without_localhost.for_sign_in(&localhost, false, &localhost);
    assert!(found.await.is_err());
}

fn random() -> fastrand::Rng {
    let seed = env::var("TEST_SEED").map_or(1, |seed| seed.parse().unwrap());
    println!("TEST_SEED={seed}");
    fastrand::Rng::with_seed(seed)
}

fn some_of_each(starts: &[(&str, Option<Place>)], end: u128) -> Vec<(u128, Place)> {
    let mut random = random();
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

async fn is_refused_when_connecting(
    server: &str,
    name: &'static str,
    leads_to_by_then: &[&str],
) -> bool {
    let numbers = |numbers: &[&str]| -> Vec<SocketAddr> {
        let number = |number: &&str| (number.parse::<IpAddr>().unwrap(), 0).into();
        numbers.iter().map(number).collect()
    };
    let at_the_check = numbers(&["203.0.113.2"]);
    let by_then = numbers(leads_to_by_then);
    let looked_up = AtomicUsize::new(0);
    let look_up: LookUp = Arc::new(move |asked| {
        assert_eq!(asked, name);
        let found = match looked_up.fetch_add(1, SeqCst) {
            0 => &at_the_check,
            _ => &by_then,
        };
        Box::pin(ready(Ok(found.clone())))
    });
    let clients = Clients::with_names(None, look_up, by_number()).unwrap();
    let address = url(&format!("https://{name}/"));
    let answered_at_home = server.contains("192.168.1.5");
    let server = url(server);
    let client = clients.for_sign_in(&server, answered_at_home, &address);
    let client = client.await.unwrap();
    let request = client.get(address).timeout(Duration::from_secs(2));
    format!("{:?}", request.send().await).contains("NotAllowed")
}

#[tokio::test]
async fn where_a_name_leads_is_checked_again_when_connecting() {
    let on_the_internet = "https://203.0.113.1/mcp";
    let at_home = "http://192.168.1.5/mcp";
    let on_its_own_host = "https://sign-in.example/mcp";
    let cases: [(_, &[&str], _); 12] = [
        (on_the_internet, &["203.0.113.2"], false),
        (on_the_internet, &["10.0.0.1"], true),
        (on_the_internet, &["203.0.113.2", "10.0.0.1"], true),
        (on_the_internet, &["169.254.169.254"], true),
        (at_home, &["203.0.113.2"], false),
        (at_home, &["10.0.0.1"], false),
        (at_home, &["169.254.169.254"], true),
        (at_home, &["10.0.0.1", "169.254.169.254"], true),
        (on_its_own_host, &["203.0.113.2"], false),
        (on_its_own_host, &["10.0.0.1"], true),
        (on_its_own_host, &["203.0.113.2", "10.0.0.1"], false),
        (on_its_own_host, &["169.254.169.254"], true),
    ];
    join_all(cases.map(async |(server, leads_to, refused)| {
        let found = is_refused_when_connecting(server, "sign-in.example", leads_to).await;
        assert_eq!(found, refused, "{server} to {leads_to:?}");
    }))
    .await;

    for server in [on_the_internet, at_home] {
        for name in ["host.docker.internal", "host.containers.internal"] {
            let found = is_refused_when_connecting(server, name, &["169.254.1.2"]).await;
            assert!(found, "{server} to {name}");
        }
    }
}
