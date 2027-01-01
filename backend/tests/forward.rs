use crate::common;

use common::*;
use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream, UnixStream},
    time::timeout,
};

struct Forwarder {
    program: Child,
    socket: PathBuf,
}

impl Forwarder {
    async fn start() -> Self {
        let name = format!("mcp-proxy-localhost-{:x}", fastrand::u64(..));
        let socket = env::temp_dir().join(name);
        let program = Self::run_at(&socket).await;
        Self { program, socket }
    }

    async fn run_at(socket: &PathBuf) -> Child {
        let program = Command::new(env!("CARGO_BIN_EXE_backend"))
            .arg("forward")
            .env_clear()
            .env("LOCALHOST_SOCKET", socket)
            .spawn()
            .unwrap();
        wait_for("The forwarder", async || {
            UnixStream::connect(socket).await.ok()
        })
        .await;
        program
    }

    async fn restart(&mut self) {
        self.program.kill().unwrap();
        self.program.wait().unwrap();
        assert!(self.socket.exists(), "the last run's socket is gone anyway");
        self.program = Self::run_at(&self.socket).await;
    }

    async fn send(&self, request: &str) -> UnixStream {
        let mut connection = UnixStream::connect(&self.socket).await.unwrap();
        connection.write_all(request.as_bytes()).await.unwrap();
        connection
    }

    async fn status(&self, request: &str) -> String {
        let first_line = read_until(&mut self.send(request).await, "\r\n").await;
        first_line.split(' ').nth(1).unwrap().to_owned()
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.program.kill().unwrap();
        self.program.wait().unwrap();
        fs::remove_file(&self.socket).unwrap();
    }
}

struct Server {
    listener: TcpListener,
    port: u16,
}

impl Server {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        Self { listener, port }
    }

    async fn next_connection(&self) -> TcpStream {
        soon(self.listener.accept()).await.unwrap().0
    }
}

async fn soon<T>(happens: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(10), happens)
        .await
        .expect("it takes over ten seconds")
}

async fn read_until(stream: &mut (impl AsyncRead + Unpin), end: &str) -> String {
    let mut read = String::new();
    while !read.ends_with(end) {
        match soon(stream.read_u8()).await {
            Ok(byte) => read.push(byte.into()),
            Err(error) => panic!("{error} after {read:?}"),
        }
    }
    read
}

async fn is_cut_off(stream: &mut (impl AsyncRead + Unpin)) -> bool {
    matches!(soon(stream.read(&mut [0; 64])).await, Ok(0) | Err(_))
}

fn lines(message: &str) -> (&str, Vec<&str>, &str) {
    let (head, body) = message.split_once("\r\n\r\n").unwrap();
    let (first, headers) = head.split_once("\r\n").unwrap();
    let mut headers: Vec<_> = headers.split("\r\n").collect();
    headers.sort_unstable();
    (first, headers, body)
}

#[tokio::test]
async fn a_request_and_its_answer_stay_as_they_are() {
    let forwarder = Forwarder::start().await;
    let server = Server::start().await;
    for (name, method, length, body) in [
        ("localhost", "POST", "content-length: 9\r\n", "a message"),
        ("127.0.0.1", "GET", "", ""),
        ("[::1]", "DELETE", "", ""),
    ] {
        let request = format!(
            "{method} /mcp/a%20b//c?key=a%26b&empty= HTTP/1.1\r\nhost: {name}:{}\r\naccept: text/event-stream\r\n\
             authorization: Bearer made-up-key-work\r\n{length}\r\n{body}",
            server.port
        );
        let mut app = forwarder.send(&request).await;
        let mut asked = server.next_connection().await;
        let arrived = read_until(&mut asked, &format!("\r\n\r\n{body}")).await;
        assert_eq!(lines(&arrived), lines(&request));

        let answer = "HTTP/1.1 307 Temporary Redirect\r\nlocation: /elsewhere\r\nmcp-session-id: made-up\r\n\
                      date: Fri, 01 Jan 2027 00:00:00 GMT\r\ncontent-length: 9\r\n\r\nan answer";
        asked.write_all(answer.as_bytes()).await.unwrap();
        let returned = read_until(&mut app, "an answer").await;
        assert_eq!(lines(&returned), lines(answer));
    }
}

#[tokio::test]
async fn nothing_leads_to_another_computer() {
    let forwarder = Forwarder::start().await;
    let trap = Trap::set().await;
    let server = Server::start().await;
    let elsewhere = format!("{}:{}", private_address(), trap.port);
    let (here, trapped) = (server.port, trap.port);
    let on_localhost = format!("GET / HTTP/1.1\r\nhost: localhost:{trapped}\r\n\r\n");
    forwarder.status(&on_localhost).await;
    assert_eq!(trap.sprung(), 1, "the trap notices nothing");

    for host in [
        &elsewhere,
        &format!("localhost@{elsewhere}"),
        &format!("localhost:{here}@{elsewhere}"),
        &format!("{elsewhere}@localhost:{trapped}"),
        &format!("localhost.example:{trapped}"),
        &format!("notes.localhost:{trapped}"),
        &format!("localhost.:{trapped}"),
        &format!("127.0.0.2:{trapped}"),
        &format!("0.0.0.0:{trapped}"),
        &format!("[::]:{trapped}"),
        &format!("localhost:{trapped}/"),
        &format!("localhost:{trapped}, {elsewhere}"),
        &format!("localhost:{}", u32::from(trapped) + 0x10000),
        "localhost:",
        "localhost:http",
        "",
    ] {
        let request = format!("GET / HTTP/1.1\r\nhost: {host}\r\n\r\n");
        assert_eq!(forwarder.status(&request).await, "421", "{host}");
    }
    let without_host = "GET / HTTP/1.1\r\n\r\n";
    assert_eq!(forwarder.status(without_host).await, "421");

    let asking_for =
        |target: &str| format!("GET {target} HTTP/1.1\r\nhost: localhost:{here}\r\n\r\n");
    for (target, arrives_as) in [
        (format!("http://{elsewhere}/mcp"), "/mcp"),
        (format!("//{elsewhere}/mcp"), &format!("//{elsewhere}/mcp")),
        (format!("@{elsewhere}"), "/"),
    ] {
        let _app = forwarder.send(&asking_for(&target)).await;
        let mut asked = server.next_connection().await;
        let arrived = read_until(&mut asked, "\r\n").await;
        assert_eq!(arrived, format!("GET {arrives_as} HTTP/1.1\r\n"));
    }
    let not_an_address = asking_for(&format!("@{elsewhere}/"));
    assert_eq!(forwarder.status(&not_an_address).await, "400");
    assert_eq!(trap.sprung(), 1);
}

#[tokio::test]
async fn no_answer_is_told_apart_from_no_connection() {
    let forwarder = Forwarder::start().await;
    let trap = Trap::set().await;
    let post = |port| {
        format!("POST / HTTP/1.1\r\nhost: localhost:{port}\r\ncontent-length: 5\r\n\r\nhello")
    };
    let nobody = Server::start().await.port;
    assert_eq!(forwarder.status(&post(nobody)).await, "502");

    assert_eq!(forwarder.status(&post(trap.port)).await, "504");
    assert_eq!(trap.sprung(), 1, "a request went out twice");
}

#[tokio::test]
async fn streams_go_through_both_ways_until_one_side_ends_them() {
    let forwarder = Forwarder::start().await;
    let server = Server::start().await;
    let start = format!(
        "POST / HTTP/1.1\r\nhost: localhost:{}\r\ntransfer-encoding: chunked\r\n\r\n5\r\nfirst\r\n",
        server.port
    );
    let answer = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n5\r\nreply\r\n";

    let mut app = forwarder.send(&start).await;
    let mut asked = server.next_connection().await;
    read_until(&mut asked, "first\r\n").await;
    asked.write_all(answer.as_bytes()).await.unwrap();
    read_until(&mut app, "reply\r\n").await;
    app.write_all(b"6\r\nsecond\r\n").await.unwrap();
    read_until(&mut asked, "second\r\n").await;
    drop(asked);
    assert!(is_cut_off(&mut app).await, "a broken answer looks complete");

    let app = forwarder.send(&start).await;
    let mut asked = server.next_connection().await;
    read_until(&mut asked, "first\r\n").await;
    drop(app);
    assert!(is_cut_off(&mut asked).await);

    let get = format!("GET / HTTP/1.1\r\nhost: localhost:{}\r\n\r\n", server.port);
    let mut waiting = Vec::new();
    for reply in ["", answer] {
        let mut app = forwarder.send(&get).await;
        let mut asked = server.next_connection().await;
        read_until(&mut asked, "\r\n\r\n").await;
        asked.write_all(reply.as_bytes()).await.unwrap();
        if !reply.is_empty() {
            read_until(&mut app, "reply\r\n").await;
        }
        drop(app);
        waiting.push(asked);
    }
    for asked in &mut waiting {
        assert!(is_cut_off(asked).await);
    }
}

#[tokio::test]
async fn it_starts_again_where_the_last_one_was_killed() {
    let mut forwarder = Forwarder::start().await;
    forwarder.restart().await;
    let elsewhere = "GET / HTTP/1.1\r\nhost: elsewhere.example\r\n\r\n";
    assert_eq!(forwarder.status(elsewhere).await, "421");
}

#[test]
fn without_a_socket_it_says_what_is_missing() {
    let done = Command::new(env!("CARGO_BIN_EXE_backend"))
        .arg("forward")
        .env_clear()
        .output()
        .unwrap();
    assert!(!done.status.success());
    let error = String::from_utf8(done.stderr).unwrap();
    assert!(error.contains("LOCALHOST_SOCKET isn't set"), "{error}");
}
