//! A Postgres for one test, and the logins to put in it.

use super::*;

/// A login to put in the database: its label, and the account whose key it holds.
pub struct Login {
    pub label: &'static str,
    pub account: &'static str,
}

/// Logins that each hold their own account's key.
pub fn logins(labels: &[&'static str]) -> Vec<Login> {
    labels
        .iter()
        .map(|label| Login {
            label,
            account: label,
        })
        .collect()
}

/// A Postgres of its own, which goes away with the test.
pub struct Database {
    container: Container,
    port: u16,
}

/// A database with nothing in it, not even tables.
pub async fn empty_database() -> Database {
    let port = free_port();
    let container = Container::start(&[
        &format!("--publish=127.0.0.1:{port}:5432"),
        "--env=POSTGRES_PASSWORD=postgres",
        POSTGRES,
        // Nobody needs its data after a power cut, and waiting for the disk takes time.
        "-c",
        "fsync=off",
    ]);
    let database = Database { container, port };
    database.wait().await;
    database
}

impl Database {
    pub(super) fn id(&self) -> &str {
        &self.container.0
    }

    pub fn url(&self) -> String {
        format!(
            "postgres://postgres:postgres@127.0.0.1:{}/postgres",
            self.port
        )
    }

    /// Runs SQL without going through any of our own code.
    pub fn sql(&self, statement: &str) {
        run(&mut self.psql(statement));
    }

    pub(super) fn psql(&self, statement: &str) -> Command {
        let mut psql = Command::new("docker");
        psql.args(["exec", self.id(), "psql", "--username=postgres"])
            .args(["--set=ON_ERROR_STOP=1", "--command", statement]);
        psql
    }

    /// Everything it holds.
    pub fn stored(&self) -> String {
        docker(&["exec", self.id(), "pg_dumpall", "--username=postgres"])
    }

    pub(super) async fn wait(&self) {
        // While it sets itself up, it answers on its socket but not on the network yet.
        wait_for("Postgres", async || {
            sqlx::PgConnection::connect(&self.url()).await.ok()
        })
        .await;
    }
}
