use super::*;
use std::{
    collections::BTreeSet,
    io::{self, Write},
    ops::Range,
    process::{ChildStdin, ChildStdout},
    sync::Mutex,
};

const DOCKER_HINT: &str =
    "If Docker isn't running, start it. In a cloud thread: dockerd > /tmp/dockerd.log 2>&1 &";

pub(super) fn run(command: &mut Command) -> String {
    let done = command
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|error| panic!("{command:?}: {error}"));
    let error = String::from_utf8_lossy(&done.stderr);
    assert!(
        done.status.success(),
        "{command:?} failed:\n{error}\n{DOCKER_HINT}"
    );
    String::from_utf8(done.stdout).unwrap()
}

pub(super) fn docker(arguments: &[&str]) -> String {
    run(Command::new("docker").args(arguments))
        .trim()
        .to_owned()
}

pub(super) struct Container(pub(super) String);

impl Container {
    pub(super) fn start(arguments: &[&str]) -> Self {
        Self(docker(&[&["run", "--detach"], arguments].concat()))
    }

    pub(super) fn address(&self, port: u16) -> String {
        docker(&["port", &self.0, &port.to_string()])
    }
}

impl Drop for Container {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "--force", "--volumes", &self.0])
            .output();
    }
}

pub(super) fn start_for_all_tests(
    what: &'static str,
    arguments: &[&str],
) -> (ChildStdin, ChildStdout) {
    let mut container = Command::new("docker")
        .args(["run", "--rm", "--interactive", "--init"])
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input = container.stdin.take().unwrap();
    let output = container.stdout.take().unwrap();
    thread::spawn(move || {
        let end = container.wait_with_output().unwrap();
        let log = String::from_utf8_lossy(&end.stderr);
        let lines: Vec<_> = log.lines().collect();
        let last = lines[lines.len().saturating_sub(20)..].join("\n");
        let _ = writeln!(
            io::stderr(),
            "\n{what} for all tests stopped, so this run ends here. Its last lines:\n{last}\n{DOCKER_HINT}"
        );
        std::process::exit(1);
    });
    (input, output)
}

pub(super) static TEST_SERVERS: LazyLock<String> = LazyLock::new(|| build("test-servers", &[]));
pub(super) static BROWSER: LazyLock<String> =
    LazyLock::new(|| build("test-servers", &["--target=browser"]));
pub(super) static DASHBOARD: LazyLock<String> = LazyLock::new(|| build("dashboard", &[]));

fn build(folder: &str, arguments: &[&str]) -> String {
    let mut build = Command::new("docker");
    let uncompressed_because_it_stays_here = "--output=type=image,compression=uncompressed";
    build.args(["build", "--quiet", uncompressed_because_it_stays_here]);
    if let Ok(certificates) = env::var("NODE_EXTRA_CA_CERTS") {
        build.arg(format!("--secret=id=ca,src={certificates}"));
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(folder);
    run(build.args(arguments).arg(folder)).trim().to_owned()
}

pub fn make_and_remove_a_network() {
    let id = docker(&[
        "network",
        "create",
        &format!("made-up-{}", fastrand::u64(..)),
    ]);
    thread::sleep(Duration::from_millis(500));
    docker(&["network", "rm", &id]);
}

pub fn official_client_tests(client_answers_at: &str) {
    run_a_test_script(&["conformance.ts", client_answers_at]);
}

pub fn official_server_tests(with: [&str; 4]) {
    run_a_test_script(&[&["conformance-server.ts"], &with[..]].concat());
}

fn run_a_test_script(script: &[&str]) {
    docker(
        &[
            &["run", "--rm", "--network=host", &*TEST_SERVERS, "node"],
            script,
        ]
        .concat(),
    );
}

pub(super) fn port_that_stays_free() -> u16 {
    const NEITHER_GIVEN_OUT_BY_THE_SYSTEM_NOR_REFUSED_BY_BROWSERS: Range<u16> = 10_081..30_000;
    static TAKEN_BY_A_TEST: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let port = fastrand::u16(NEITHER_GIVEN_OUT_BY_THE_SYSTEM_NOR_REFUSED_BY_BROWSERS);
        let nobody_listens = TcpStream::connect(("127.0.0.1", port)).is_err();
        if nobody_listens && TAKEN_BY_A_TEST.lock().unwrap().insert(port) {
            return port;
        }
    }
}
