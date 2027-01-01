use super::*;
use crate::upstream::failure::leads_nowhere;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const NAMES_OF_THE_COMPUTER: [&str; 2] = ["host.docker.internal", "host.containers.internal"];

async fn server_that_answers(answer: impl Fn(u16) -> String) -> (u16, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let answer = format!("HTTP/1.1 {}\r\ncontent-length: 0\r\n\r\n", answer(port));
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            count.fetch_add(1, SeqCst);
            assert!(stream.read(&mut [0; 1000]).await.unwrap() > 0);
            stream.write_all(answer.as_bytes()).await.unwrap();
        }
    });
    (port, asked)
}

fn every_name_leads_to(address: IpAddr) -> LookUp {
    Arc::new(move |_| Box::pin(ready(Ok(vec![(address, 0).into()]))))
}

#[test]
fn a_number_that_no_server_should_have_is_refused() {
    let clients = Clients::with_names(None, names(&[]), by_number()).unwrap();
    let is_refused = |address: &str| match clients.for_server(&url(address)) {
        Ok(_) => false,
        Err(failure) => matches!(failure, Failure::LeadsNowhere),
    };
    for address in [
        "http://169.254.169.254/mcp",
        "http://169.254.1.2:8000/mcp",
        "http://0.0.0.1/mcp",
        "https://240.0.0.1/mcp",
        "http://224.0.0.1/mcp",
        "http://2852039166/mcp",
        "http://[fe80::1]/mcp",
        "http://[::ffff:169.254.169.254]/mcp",
    ] {
        assert!(is_refused(address), "{address}");
    }
    for address in [
        "https://203.0.113.1/mcp",
        "http://192.168.1.5:8000/mcp",
        "http://100.64.0.1/mcp",
        "http://[fd00::5]/mcp",
        "https://[2001:db8::1]/mcp",
        "https://mcp.example/mcp",
    ] {
        assert!(!is_refused(address), "{address}");
    }
}

#[tokio::test]
async fn only_the_computers_own_names_may_lead_to_an_address_that_no_server_should_have() {
    let (port, asked) = server_that_answers(|_| "200 OK".into()).await;
    let look_up = every_name_leads_to(own_address_in_the_network());
    let nowhere: PlaceOf = Arc::new(|_| Place::Nowhere);
    let clients = Clients::with_names(None, look_up, nowhere).unwrap();
    let ask = async |name: &str| {
        let address = url(&format!("http://{name}:{port}/mcp"));
        let client = clients.for_server(&address).unwrap();
        client.post(address).send().await
    };
    for name in NAMES_OF_THE_COMPUTER {
        assert!(ask(name).await.is_ok(), "{name}");
    }
    assert_eq!(asked.load(SeqCst), 2);
    for name in [
        "mcp.example",
        "host.docker.internal.example.com",
        "host.docker.internal.",
        "other.host.docker.internal",
        "ghost.docker.internal",
        "docker.internal",
        "host.containers.internal.example.com",
    ] {
        let error = ask(name).await.unwrap_err();
        assert!(leads_nowhere(&error), "{name}: {error:?}");
    }
    assert_eq!(asked.load(SeqCst), 2);
}

#[tokio::test]
async fn a_name_cant_lead_to_such_an_address_later() {
    let (port, asked) = server_that_answers(|_| "200 OK".into()).await;
    let at_first = own_address_in_the_network();
    let looked_up = AtomicUsize::new(0);
    let look_up: LookUp = Arc::new(move |_| {
        let later: IpAddr = [169, 254, 169, 254].into();
        let found = match looked_up.fetch_add(1, SeqCst) {
            0 => vec![at_first],
            1 => vec![later],
            _ => vec![at_first, later],
        };
        let found = found.into_iter().map(|ip| (ip, 0).into()).collect();
        Box::pin(ready(Ok(found)))
    });
    let clients = Clients::with_names(None, look_up, by_number()).unwrap();
    let address = url(&format!("http://mcp.example:{port}/mcp"));
    let client = clients.for_server(&address).unwrap();
    assert!(client.post(address.clone()).send().await.is_ok());
    for _ in 0..2 {
        let error = client.post(address.clone()).send().await.unwrap_err();
        assert!(leads_nowhere(&error), "{error:?}");
    }
    assert_eq!(asked.load(SeqCst), 1);
}

#[tokio::test]
async fn no_server_leads_to_the_computers_own_names() {
    for name in NAMES_OF_THE_COMPUTER {
        let elsewhere =
            |port| format!("307 Temporary Redirect\r\nlocation: http://{name}:{port}/mcp");
        let (port, asked) = server_that_answers(elsewhere).await;
        let look_up = every_name_leads_to(own_address_in_the_network());
        let clients = Clients::with_names(None, look_up, by_number()).unwrap();
        let address = url(&format!("http://mcp.example:{port}/mcp"));
        let client = clients.for_server(&address).unwrap();
        let answer = client.post(address).send().await.unwrap();
        assert_eq!(answer.status(), 307, "{name}");
        assert_eq!(asked.load(SeqCst), 1, "{name}");
    }
}
