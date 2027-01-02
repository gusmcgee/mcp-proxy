use super::*;
use sqlx::{AssertSqlSafe, PgConnection};
use std::{
    process::ChildStdin,
    sync::atomic::{AtomicUsize, Ordering},
};

const LOSES_DATA_ONLY_IN_A_POWER_CUT: &str = "fsync=off";
const EACH_LOG_LINE_NAMES_ITS_DATABASE: &str = "log_line_prefix=%d ";
const IN_MEMORY_SO_THAT_THE_NEXT_RUN_NEVER_WAITS_FOR_ITS_DELETION: &str =
    "--tmpfs=/var/lib/postgresql";
const ENOUGH_FOR_ALL_TESTS: &str = "max_connections=500";
const STOP_WHEN_THE_INPUT_ENDS: &str =
    "exec 3<&0; (cat <&3; kill -INT 1) & exec docker-entrypoint.sh postgres \"$@\" >&2";
const NAME_OF_A_TESTS_DATABASE: &str = "test_";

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

struct Postgres {
    container: String,
    port: u16,
}

struct SharedPostgres {
    postgres: Postgres,
    _stops_when_the_tests_end: ChildStdin,
}

static SHARED: LazyLock<SharedPostgres> = LazyLock::new(|| {
    let port = port_that_stays_free();
    let container = format!("mcp-trunk-tests-{}", std::process::id());
    let name = format!("--name={container}");
    let options = Postgres::options(port);
    let mut arguments = vec![
        &*name,
        "--entrypoint=sh",
        IN_MEMORY_SO_THAT_THE_NEXT_RUN_NEVER_WAITS_FOR_ITS_DELETION,
    ];
    arguments.extend(options.iter().map(String::as_str));
    arguments.extend([POSTGRES, "-c", STOP_WHEN_THE_INPUT_ENDS, "sh"]);
    arguments.extend(Postgres::SETTINGS);
    let (input, _) = start_for_all_tests("The Postgres", &arguments);
    SharedPostgres {
        postgres: Postgres { container, port },
        _stops_when_the_tests_end: input,
    }
});

impl Postgres {
    const SETTINGS: [&str; 6] = [
        "-c",
        LOSES_DATA_ONLY_IN_A_POWER_CUT,
        "-c",
        EACH_LOG_LINE_NAMES_ITS_DATABASE,
        "-c",
        ENOUGH_FOR_ALL_TESTS,
    ];

    fn options(port: u16) -> [String; 2] {
        [
            format!("--publish=127.0.0.1:{port}:5432"),
            "--env=POSTGRES_PASSWORD=postgres".into(),
        ]
    }

    fn url(&self, database: &str) -> String {
        format!(
            "postgres://postgres:postgres@127.0.0.1:{}/{database}",
            self.port
        )
    }

    async fn connect(&self) -> PgConnection {
        wait_for("Postgres", async || {
            PgConnection::connect(&self.url("postgres")).await.ok()
        })
        .await
    }
}

enum Server {
    Shared,
    Own(Postgres, Container),
}

pub struct Database {
    server: Server,
    name: String,
}

pub async fn empty_database() -> Database {
    static MADE: AtomicUsize = AtomicUsize::new(0);
    let number = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("{NAME_OF_A_TESTS_DATABASE}{number}");
    let create = AssertSqlSafe(format!("create database {name}"));
    let mut connection = SHARED.postgres.connect().await;
    sqlx::raw_sql(create)
        .execute(&mut connection)
        .await
        .unwrap();
    Database {
        server: Server::Shared,
        name,
    }
}

pub async fn postgres_of_its_own() -> Database {
    let port = port_that_stays_free();
    let options = Postgres::options(port);
    let mut arguments: Vec<_> = options.iter().map(String::as_str).collect();
    arguments.push(POSTGRES);
    arguments.extend(Postgres::SETTINGS);
    let container = Container::start(&arguments);
    let postgres = Postgres {
        container: container.0.clone(),
        port,
    };
    postgres.connect().await;
    Database {
        server: Server::Own(postgres, container),
        name: "postgres".into(),
    }
}

impl Database {
    fn postgres(&self) -> &Postgres {
        match &self.server {
            Server::Shared => &SHARED.postgres,
            Server::Own(postgres, _) => postgres,
        }
    }

    pub(super) fn id(&self) -> String {
        format!("{}-{}", self.postgres().container, self.name)
    }

    pub fn url(&self) -> String {
        self.postgres().url(&self.name)
    }

    pub fn sql(&self, statement: &str) {
        run(&mut self.psql(statement));
    }

    pub(super) fn psql(&self, statement: &str) -> Command {
        let mut psql = Command::new("docker");
        psql.args(["exec", &self.postgres().container, "psql"])
            .args(["--username=postgres", "--dbname", &self.name])
            .args(["--set=ON_ERROR_STOP=1", "--command", statement]);
        psql
    }

    pub async fn lock(&self, table: &str) -> PgConnection {
        let mut until_dropped = PgConnection::connect(&self.url()).await.unwrap();
        let lock = format!("begin; lock table {table}");
        sqlx::raw_sql(AssertSqlSafe(lock))
            .execute(&mut until_dropped)
            .await
            .unwrap();
        until_dropped
    }

    pub async fn calls(&self) -> Vec<Value> {
        let mut connection = PgConnection::connect(&self.url()).await.unwrap();
        sqlx::query_scalar("select to_jsonb(calls) from calls order by id")
            .fetch_all(&mut connection)
            .await
            .unwrap()
    }

    pub fn stored(&self) -> String {
        let container = &self.postgres().container;
        docker(&[
            "exec",
            container,
            "pg_dump",
            "--username=postgres",
            &self.name,
        ])
    }

    pub(super) fn logs(&self) -> String {
        let done = Command::new("docker")
            .args(["logs", &self.postgres().container])
            .output()
            .unwrap();
        let mut of_another_test = false;
        String::from_utf8_lossy(&done.stderr)
            .split_inclusive('\n')
            .filter(|line| {
                let goes_on = line.starts_with('\t');
                if !goes_on {
                    of_another_test = line.starts_with(NAME_OF_A_TESTS_DATABASE)
                        && !line.starts_with(&format!("{} ", self.name));
                }
                !of_another_test
            })
            .collect()
    }

    pub(super) fn stop(&self) {
        docker(&["kill", self.container_that_can_stop()]);
    }

    pub(super) async fn start(&self) {
        docker(&["start", self.container_that_can_stop()]);
        self.postgres().connect().await;
    }

    fn container_that_can_stop(&self) -> &str {
        match &self.server {
            Server::Own(postgres, _) => &postgres.container,
            Server::Shared => {
                panic!("other tests use this Postgres too, so start on `postgres_of_its_own()`")
            }
        }
    }
}
