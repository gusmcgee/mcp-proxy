use super::*;

pub struct Login {
    pub label: &'static str,
    pub account: &'static str,
}

pub fn logins(labels: &[&'static str]) -> Vec<Login> {
    labels
        .iter()
        .map(|label| Login {
            label,
            account: label,
        })
        .collect()
}

pub struct Database {
    container: Container,
    port: u16,
}

pub async fn empty_database() -> Database {
    let port = port_that_stays_free();
    let loses_data_only_in_a_power_cut = "fsync=off";
    let container = Container::start(&[
        &format!("--publish=127.0.0.1:{port}:5432"),
        "--env=POSTGRES_PASSWORD=postgres",
        POSTGRES,
        "-c",
        loses_data_only_in_a_power_cut,
    ]);
    let database = Database { container, port };
    database.wait_for_its_port().await;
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

    pub fn sql(&self, statement: &str) {
        run(&mut self.psql(statement));
    }

    pub(super) fn psql(&self, statement: &str) -> Command {
        let mut psql = Command::new("docker");
        psql.args(["exec", self.id(), "psql", "--username=postgres"])
            .args(["--set=ON_ERROR_STOP=1", "--command", statement]);
        psql
    }

    pub fn stored(&self) -> String {
        docker(&["exec", self.id(), "pg_dumpall", "--username=postgres"])
    }

    pub(super) async fn wait_for_its_port(&self) {
        wait_for("Postgres", async || {
            sqlx::PgConnection::connect(&self.url()).await.ok()
        })
        .await;
    }
}
