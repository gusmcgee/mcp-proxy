import json
import os
import re
import shutil
import socket
import tempfile
import time
import unittest
from contextlib import suppress
from pathlib import Path
from threading import Thread
from unittest import mock
from urllib.error import HTTPError

from started import PASSWORD, ROOT, Copy, docker, run

COPY = int(os.environ.get("COPY", "0"))
DASHBOARD_PORT = 8820 + 2 * COPY
APP_PORT = DASHBOARD_PORT + 1
APP = Copy(
    f"mcp-trunk-test-{COPY}",
    "compose.yaml",
    DASHBOARD_PORT,
    ["backend", "dashboard", "localhost"],
    DASHBOARD_PORT=str(DASHBOARD_PORT),
    APP_PORT=str(APP_PORT),
)
POSTGRES = re.findall(r"postgres:\S+@sha256:\w+", (ROOT / "compose.yaml").read_text())[0]
SECRETS = {
    "/key/key": ("400", "65532", 32),
    "/passwords/postgres-password": ("400", "70", 64),
    "/passwords/backend-pgpass": ("400", "65532", 78),
}


def in_the_volumes(script):
    volumes = [f"--volume={APP.project}_{name}:/{name}" for name in ("key", "passwords")]
    return docker("run", "--rm", *volumes, "--tmpfs=/var/lib/postgresql", POSTGRES, "sh", "-euc", script)


def made():
    return in_the_volumes("find /key /passwords -type f -exec sha256sum {} +")


def sql(statement, user="postgres"):
    return docker(
        "exec",
        APP.container("postgres"),
        "psql",
        f"--username={user}",
        "--dbname=postgres",
        "--no-align",
        "--tuples-only",
        "--command",
        statement,
    ).split()


def note_what_it_is_asked(server, asked):
    with suppress(OSError):
        while True:
            connection, _ = server.accept()
            with connection:
                asked.append(connection.recv(1000).decode())


def has_ipv6():
    try:
        socket.create_server(("::1", 0), family=socket.AF_INET6).close()
    except OSError:
        return False
    return True


class TheApp(unittest.TestCase):
    def setUp(self):
        self.clean_up()
        self.addCleanup(self.clean_up)

    def clean_up(self):
        APP.works("down", "--volumes")

    def version(self, file, old, new):
        folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, folder)
        newer = folder / "newer"
        shutil.copytree(ROOT, newer, ignore=shutil.ignore_patterns(".git", ".env", "target", "node_modules"))
        text = (newer / file).read_text()
        self.assertIn(old, text)
        (newer / file).write_text(text.replace(old, new))
        return newer

    def password_works(self):
        self.assertEqual(APP.api("state"), {"state": "signed_out"})
        APP.api("session", {"password": PASSWORD})

    def test_everything_is_still_there_after_a_stop_and_an_update(self):
        APP.works("up", "--wait")
        self.assertEqual(
            {(host, port) for host, port, _ in APP.published()},
            {("127.0.0.1", str(DASHBOARD_PORT)), ("127.0.0.1", str(APP_PORT))},
        )
        APP.set_password(APP.works("logs", "backend"))
        before = made()

        APP.works("stop")
        APP.works("up", "--wait")
        self.password_works()

        run("docker", "exec", APP.container("dashboard"), "kill", "1")
        deadline = time.monotonic() + 30
        while (
            docker("inspect", "--format", "{{.RestartCount}} {{.State.Health.Status}}", APP.container("dashboard"))
            != "1 healthy\n"
        ):
            self.assertLess(time.monotonic(), deadline, "a part that crashed stays down")
            time.sleep(0.2)

        APP.works(
            "up",
            "--wait",
            folder=self.version("dashboard/index.html", "<title>MCP Trunk</title>", "<title>newer</title>"),
        )
        self.assertIn("<title>newer</title>", APP.page())
        self.password_works()

        APP.works("down")
        APP.works("up", "--wait")
        self.password_works()
        self.assertEqual(made(), before)

    def test_a_forgotten_password_can_be_set_again(self):
        APP.works("up", "--wait")
        APP.set_password(APP.works("logs", "backend"))
        APP.set_password(APP.works("exec", "--no-TTY", "backend", "backend", "reset-password"))
        self.password_works()

    def test_only_the_part_that_needs_a_secret_can_read_it(self):
        APP.works("up", "--wait")
        found = in_the_volumes("find /key /passwords -type f -exec stat -c '%n %a %u %s' {} +").splitlines()
        self.assertEqual({name: (mode, owner, int(size)) for name, mode, owner, size in map(str.split, found)}, SECRETS)
        code, output = APP.compose("exec", "--no-TTY", "backend", "cat", "/passwords/postgres-password")
        self.assertEqual((code, "Permission denied" in output), (1, True), output)

        passwords = in_the_volumes(
            "cat /passwords/postgres-password; echo; cut -d : -f 5 /passwords/backend-pgpass"
        ).split()
        self.assertEqual(len(set(passwords)), 2)
        shown = docker("inspect", *APP.containers()) + APP.works("logs")
        for password in passwords:
            self.assertRegex(password, r"^\w{64}$")
            self.assertNotIn(password, shown)
        sql("alter role postgres set default_transaction_read_only = on")
        code, output = APP.compose("up", "--detach")
        self.assertEqual(code, 1, output)
        logs = APP.works("logs")
        self.assertIn("cannot execute ALTER ROLE", logs)
        for password in passwords:
            self.assertNotIn(password, logs, "a failed start shows a password")
        mounted = {
            mount["Name"]
            for container in json.loads(docker("inspect", *APP.containers()))
            for mount in container["Mounts"]
            if mount["Type"] == "volume"
        }
        self.assertEqual(mounted, set(APP.volumes()), "a container left a volume without a name")

    def test_a_part_that_answers_requests_can_change_nothing_but_its_volumes(self):
        APP.works("up", "--wait")
        for part in ("backend", "dashboard", "localhost"):
            with self.subTest(part):
                rights = APP.works(
                    "exec", "--no-TTY", part, "grep", "-E", "CapBnd|NoNewPrivs", "/proc/1/status"
                ).split()
                self.assertEqual(rights, ["CapBnd:", "0000000000000000", "NoNewPrivs:", "1"])
                code, output = APP.compose("exec", "--no-TTY", "--user", "root", part, "touch", "/made-up")
                self.assertEqual((code, "Read-only file system" in output), (1, True), output)

    def test_the_backend_reaches_servers_that_only_this_computer_can_reach(self):
        APP.works("up", "--wait")
        secret = APP.set_password(APP.works("logs", "backend"))
        for address, family in {
            "127.0.0.1": socket.AF_INET,
            **({"::1": socket.AF_INET6} if has_ipv6() else {}),
            docker(
                "network", "inspect", "--format={{(index .IPAM.Config 0).Gateway}}", "bridge"
            ).strip(): socket.AF_INET,
        }.items():
            with self.subTest(address), socket.create_server((address, 0), family=family) as server:
                asked = []
                Thread(target=note_what_it_is_asked, args=[server, asked], daemon=True).start()
                host = f"localhost:{server.getsockname()[1]}"
                with self.assertRaises(HTTPError) as no_mcp_server:
                    APP.api("logins/check", {"url": f"http://{host}/mcp"}, secret)
                self.assertEqual(no_mcp_server.exception.code, 422)
                self.assertTrue(asked, no_mcp_server.exception.read().decode())
                self.assertIn(f"host: {host}\r\n", asked[0])

        volumes = {
            container["Config"]["Labels"]["com.docker.compose.service"]: {
                mount["Name"].removeprefix(f"{APP.project}_") for mount in container["Mounts"]
            }
            for container in json.loads(docker("inspect", *APP.containers()))
        }
        self.assertEqual(volumes["localhost"], {"localhost"}, "the forwarder gets more than it needs")
        self.assertEqual({part for part in volumes if "localhost" in volumes[part]}, {"backend", "localhost"})

    def test_its_parts_talk_directly_when_dockers_settings_name_a_proxy(self):
        settings = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, settings)
        proxy = "http://someone:made-up-key-proxy@127.0.0.1:9"
        (settings / "config.json").write_text(json.dumps({"proxies": {"default": {"httpProxy": proxy}}}))
        APP.works("build")
        with mock.patch.dict(APP.environment, DOCKER_CONFIG=str(settings)):
            APP.works("up", "--wait")
        for part in ("backend", "dashboard"):
            self.assertIn(proxy, docker("inspect", APP.container(part)))
        secret = APP.set_password(APP.works("logs", "backend"))
        with socket.create_server(("127.0.0.1", 0)) as server:
            asked = []
            Thread(target=note_what_it_is_asked, args=[server, asked], daemon=True).start()
            with self.assertRaises(HTTPError) as no_mcp_server:
                APP.api("logins/check", {"url": f"http://localhost:{server.getsockname()[1]}/mcp"}, secret)
            no_mcp_server.exception.close()
        self.assertTrue(asked)
        self.assertNotIn("proxy", asked[0].lower())

    def test_the_backend_has_a_database_user_of_its_own(self):
        APP.works("up", "--wait")
        APP.set_password(APP.works("logs", "backend"))
        connected = "select distinct usename from pg_stat_activity where client_addr is not null"
        self.assertEqual(sql(connected), ["backend"])

        sql("create function format(text, name) returns text return 'alter role backend superuser'", user="backend")
        sql("create table for_the_next_start_to_hand_over ()")
        APP.works("up", "--wait")
        for refused in (
            "copy (select 1) to program 'true'",
            "alter role postgres password 'made-up'",
            "create role other",
        ):
            with self.subTest(refused), self.assertRaisesRegex(AssertionError, "permission denied"):
                sql(refused, user="backend")
        self.assertEqual(sql("select distinct tableowner from pg_tables where schemaname = 'public'"), ["backend"])

    def test_it_never_makes_a_second_key_for_the_same_data(self):
        APP.works("up", "--wait")
        APP.set_password(APP.works("logs", "backend"))
        before = made()
        for file in SECRETS:
            with self.subTest(file):
                in_the_volumes(f"mv {file} {file}.away")
                code, output = APP.compose("up", "--detach")
                self.assertEqual(code, 1, output)
                self.assertIn(f"The {Path(file).name} can't be found", APP.works("logs", "secrets"))
                in_the_volumes(f"[ ! -e {file} ] && mv {file}.away {file}")
                APP.works("up", "--wait")
                self.password_works()
        self.assertEqual(made(), before)

        APP.works("down")
        docker("volume", "rm", f"{APP.project}_key", f"{APP.project}_passwords")
        code, output = APP.compose("up", "--detach")
        self.assertEqual(code, 1, output)
        self.assertEqual(made(), "")

    def test_a_first_start_that_was_cut_short_goes_on_with_the_same_key(self):
        APP.works("run", "--rm", "secrets")
        in_the_volumes("rm /passwords/*")
        key = made()
        APP.works("up", "--wait")
        self.assertIn(key, made())

    def test_it_says_when_a_new_version_does_not_come_up(self):
        APP.works("up", "--wait")
        APP.set_password(APP.works("logs", "backend"))

        code, output = APP.compose(
            "up", "--detach", folder=self.version("dashboard/Dockerfile", "RUN npm run build", "RUN exit 1")
        )
        self.assertEqual(code, 1, output)
        self.password_works()

        code, output = APP.compose(
            "up",
            "--detach",
            folder=self.version("backend/Dockerfile", 'CMD ["backend"]', 'CMD ["backend", "made-up-word"]'),
        )
        self.assertEqual(code, 1, output)

        APP.works("up", "--wait")
        self.password_works()


class Settings(unittest.TestCase):
    def read(self, env=""):
        with tempfile.TemporaryDirectory() as folder:
            shutil.copy(ROOT / "compose.yaml", folder)
            Path(folder, ".env").write_text(env)
            code, output = run("docker", "compose", "config", "--format", "json", folder=folder)
        self.assertEqual(code, 0, output)
        app = json.loads(output)
        ports = {
            name: [(port["host_ip"], port["published"]) for port in service.get("ports", [])]
            for name, service in app["services"].items()
        }
        backend = app["services"]["backend"]["environment"]
        return app["name"], ports["dashboard"], ports["backend"], backend["PUBLIC_ADDRESS"], backend["DASHBOARD_PORT"]

    def test_it_starts_without_any_and_a_file_changes_them(self):
        for env, expected in {
            "": ("mcp-trunk", [("127.0.0.1", "8800")], [("127.0.0.1", "8801")], "http://localhost:8801", "8800"),
            "DASHBOARD_PORT=9000\nAPP_PORT=9001": (
                "mcp-trunk",
                [("127.0.0.1", "9000")],
                [("127.0.0.1", "9001")],
                "http://localhost:9001",
                "9000",
            ),
            "DASHBOARD_PORT=880\nAPP_PORT=881\nPUBLIC_ADDRESS=https://machine.example\nPUBLIC_DASHBOARD_PORT=8443": (
                "mcp-trunk",
                [("127.0.0.1", "880")],
                [("127.0.0.1", "881")],
                "https://machine.example",
                "8443",
            ),
        }.items():
            with self.subTest(env):
                self.assertEqual(self.read(env), expected)


if __name__ == "__main__":
    unittest.main()
