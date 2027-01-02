use super::{run, wait_for};
use std::{
    env, fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
};
use tokio::net::UnixStream;

pub struct Forwarder {
    program: Child,
    pub socket: PathBuf,
}

impl Forwarder {
    pub async fn start() -> Self {
        let name = format!("mcp-trunk-localhost-{:x}", fastrand::u64(..));
        Self::start_at(env::temp_dir().join(name)).await
    }

    pub async fn start_at(socket: PathBuf) -> Self {
        let program = Self::run_at(&socket).await;
        Self { program, socket }
    }

    async fn run_at(socket: &PathBuf) -> Child {
        let program = Command::new(env!("CARGO_BIN_EXE_backend"))
            .arg("forward")
            .env_clear()
            .env("LOCALHOST_SOCKET", socket)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        wait_for("The forwarder", async || {
            UnixStream::connect(socket).await.ok()
        })
        .await;
        program
    }

    pub async fn restart(&mut self) {
        self.stop();
        assert!(self.socket.exists(), "the last run's socket is gone anyway");
        self.start_again().await;
    }

    pub(super) async fn start_again(&mut self) {
        self.program = Self::run_at(&self.socket).await;
    }

    pub(super) fn ask_to_stop(&self) {
        let pid = self.program.id().to_string();
        run(Command::new("kill").args(["-TERM", &pid]));
    }

    pub(super) async fn stopped(&mut self) {
        wait_for("The end of the forwarder", async || {
            self.program.try_wait().unwrap()
        })
        .await;
    }

    fn stop(&mut self) {
        self.program.kill().unwrap();
        self.program.wait().unwrap();
    }
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.stop();
        let _ = fs::remove_file(&self.socket);
    }
}
