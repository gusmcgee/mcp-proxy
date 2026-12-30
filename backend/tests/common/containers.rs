//! Docker: the images that tests need, and containers that go away with them.

use super::*;
use std::{collections::BTreeSet, sync::Mutex};

const DOCKER_HINT: &str =
    "If Docker isn't running, start it. In a cloud thread: dockerd > /tmp/dockerd.log 2>&1 &";

/// Runs a command to its end and returns what it printed.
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

/// A container that goes away with the test.
pub(super) struct Container(pub(super) String);

impl Container {
    pub(super) fn start(arguments: &[&str]) -> Self {
        Self(docker(&[&["run", "--detach"], arguments].concat()))
    }

    /// The address on this machine that leads to `port` in the container.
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

/// The image with the test server, Claude Code and Codex. Docker builds each image once and then only compares the files.
pub(super) static TEST_SERVERS: LazyLock<String> = LazyLock::new(|| build("test-servers", &[]));
pub(super) static BROWSER: LazyLock<String> =
    LazyLock::new(|| build("test-servers", &["--target=browser"]));
pub(super) static DASHBOARD: LazyLock<String> = LazyLock::new(|| build("dashboard", &[]));

/// Builds the image of one of the repository's folders.
fn build(folder: &str, arguments: &[&str]) -> String {
    let mut build = Command::new("docker");
    build.args([
        "build",
        "--quiet",
        "--network",
        "host",
        "--build-arg",
        "HTTPS_PROXY",
    ]);
    if let Ok(certificates) = env::var("NODE_EXTRA_CA_CERTS") {
        build.arg(format!("--secret=id=ca,src={certificates}"));
    }
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join(folder);
    run(build.args(arguments).arg(folder)).trim().to_owned()
}

/// A port that nobody uses. The system gives these to nobody by itself, and no other test gets the same one, so it's
/// still free after a restart.
pub(super) fn free_port() -> u16 {
    static GIVEN: Mutex<BTreeSet<u16>> = Mutex::new(BTreeSet::new());
    loop {
        let port = fastrand::u16(10_000..30_000);
        if TcpListener::bind(("127.0.0.1", port)).is_ok() && GIVEN.lock().unwrap().insert(port) {
            return port;
        }
    }
}
