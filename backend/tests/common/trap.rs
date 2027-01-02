use super::docker;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::SeqCst},
};
use tokio::net::TcpListener;

pub struct Trap {
    pub port: u16,
    connections: Arc<AtomicUsize>,
}

impl Trap {
    pub async fn set() -> Self {
        let listener = match TcpListener::bind("[::]:0").await {
            Ok(listener) => listener,
            // Some machines have no IPv6.
            Err(_) => TcpListener::bind("0.0.0.0:0").await.unwrap(),
        };
        let port = listener.local_addr().unwrap().port();
        let connections = Arc::<AtomicUsize>::default();
        let seen = connections.clone();
        tokio::spawn(async move {
            while let Ok(_still_open) = listener.accept().await {
                seen.fetch_add(1, SeqCst);
            }
        });
        Self { port, connections }
    }

    pub fn sprung(&self) -> usize {
        self.connections.load(SeqCst)
    }
}

pub fn private_address() -> String {
    let gateway = "--format={{(index .IPAM.Config 0).Gateway}}";
    docker(&["network", "inspect", gateway, "bridge"])
}
