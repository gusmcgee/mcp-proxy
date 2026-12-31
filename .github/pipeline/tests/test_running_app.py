import copy
import ipaddress
import json
import os
import socket
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).parents[3]
sys.path.insert(0, str(ROOT / ".github/pipeline"))
import running_app

CONFIG = json.loads((ROOT / ".github/pipeline/config.json").read_text())


def docker(*arguments):
    return subprocess.run(["docker", *arguments], check=True, capture_output=True, text=True).stdout


class Case(unittest.TestCase):
    def assert_nothing_left(self):
        label = f"label=com.docker.compose.project={running_app.PROJECT}"
        for kind in (["ps", "--all"], ["volume", "ls"], ["network", "ls"]):
            self.assertEqual(docker(*kind, "--quiet", "--filter", label), "", kind)


class RealApp(Case):
    def test_the_real_app_starts_cut_off_and_a_browser_next_to_it_reaches_it(self):
        self.addCleanup(self.assert_nothing_left)
        self.addCleanup(running_app.stop)
        word = running_app.start(ROOT, CONFIG)
        look = f"Promise.all(['{running_app.CHECK_PAGE}', '{running_app.ADDRESS}'].map((url) => fetch(url).then((page) => page.text()))).then(([word, app]) => console.log(word, app.includes('<script')))"
        self.assertEqual(
            docker(
                "run",
                "--rm",
                "--network",
                running_app.DASHBOARD_NETWORK,
                "--entrypoint",
                "node",
                CONFIG["browser"],
                "-e",
                look,
            ),
            f"{word} true\n",
        )
        which_want_a_sign_in = f"Promise.all({json.dumps(running_app.TEST_SERVERS)}.map((url) => fetch(url, {{ method: 'POST' }}))).then((all) => console.log(all.map((one) => one.status === 401)))"
        self.assertEqual(
            docker("exec", f"{running_app.PROJECT}-test-server-1", "node", "-e", which_want_a_sign_in),
            "[ false, true ]\n",
        )

        containers = docker(
            "ps", "--quiet", "--filter", f"label=com.docker.compose.project={running_app.PROJECT}"
        ).split()
        self.assertGreaterEqual(len(containers), 6)
        networks = set()
        for container in json.loads(docker("inspect", *containers)):
            self.assertFalse(any(container["NetworkSettings"]["Ports"].values()), container["Name"])
            networks |= {network["NetworkID"] for network in container["NetworkSettings"]["Networks"].values()}
        networks = json.loads(docker("network", "inspect", *networks))
        self.assertEqual({network["Internal"] for network in networks}, {True})
        with socket.create_server(("0.0.0.0", 0)) as here:
            port = here.getsockname()[1]
            socket.create_connection(("127.0.0.1", port), 5).close()
            for network in networks:
                where_docker_puts_this_machine = next(
                    ipaddress.ip_network(network["IPAM"]["Config"][0]["Subnet"]).hosts()
                )
                reach = f"require('net').connect({port}, '{where_docker_puts_this_machine}').setTimeout(1000, () => process.exit(1)).on('error', () => process.exit(1)).on('connect', () => process.exit(0))"
                for name in ("test-server", "the-check"):
                    reached = subprocess.run(
                        ["docker", "exec", f"{running_app.PROJECT}-{name}-1", "node", "-e", reach],
                        capture_output=True,
                        check=False,
                    )
                    self.assertEqual((reached.returncode, reached.stderr), (1, b""), where_docker_puts_this_machine)


class BrokenApp(Case):
    def start(self, text, **environment):
        with tempfile.TemporaryDirectory() as folder, mock.patch.dict(os.environ, environment):
            Path(folder, "compose.yaml").write_text(text)
            try:
                running_app.start(folder, {**CONFIG, "app": ["compose.yaml"]})
                self.fail("it started")
            except running_app.AppFailed as error:
                return str(error)
            finally:
                running_app.stop()
                self.assert_nothing_left()

    def service(self, script, more=""):
        return f"{{ image: '{CONFIG['browser']}', entrypoint: [node, -e, {json.dumps(script)}]{more} }}"

    def test_an_app_that_stops_is_the_changes_fault_and_its_log_says_why(self):
        self.assertIn(
            "it broke",
            self.start(f"services: {{ dashboard: {self.service('console.log(`it broke`); process.exit(1)')} }}"),
        )

    def test_no_container_gets_the_reviewers_token_by_its_name_or_when_compose_reads_a_setting_twice(self):
        script = "console.log('it got', process.env.ONCE, process.env.TWICE, process.env.CLAUDE_CODE_OAUTH_TOKEN); process.exit(1)"
        more = ", environment: { ONCE: '${CLAUDE_CODE_OAUTH_TOKEN:-none}', TWICE: '$${CLAUDE_CODE_OAUTH_TOKEN:-none}', CLAUDE_CODE_OAUTH_TOKEN: }"
        log = self.start(
            f"services: {{ dashboard: {self.service(script, more)} }}", CLAUDE_CODE_OAUTH_TOKEN="made-up-token"
        )
        self.assertIn("it got none ${CLAUDE_CODE_OAUTH_TOKEN:-none} undefined", log)

    def test_an_app_that_nobody_can_sign_in_to_does_not_count_as_running(self):
        serve = "require('http').createServer((_, answer) => answer.end('An empty page')).listen(8080)"
        say = "console.log('The one-time code for the dashboard is abc'); require('net').createServer().listen(8000)"
        connect = "require('net').connect(8000).on('connect', () => process.exit(0))"
        has_spoken = f", healthcheck: {{ test: [CMD, node, -e, {json.dumps(connect)}], interval: 1s }}"
        log = self.start(f"services: {{ dashboard: {self.service(serve)}, backend: {self.service(say, has_spoken)} }}")
        self.assertIn("can't sign in", log)
        self.assertIn("An empty page", log)

    def test_an_app_that_does_not_build_is_the_changes_fault(self):
        with (
            mock.patch.object(
                running_app,
                "read_where_only_the_change_is",
                return_value={"services": {"dashboard": {"build": {"context": "/nowhere"}}}},
            ),
            mock.patch.object(running_app, "contain", side_effect=lambda app, *_: app),
        ):
            self.assertIn("doesn't build", self.start(""))

    def test_compose_reads_nothing_outside_the_change(self):
        with tempfile.NamedTemporaryFile("w", suffix=".yaml") as outside:
            outside.write("TOKEN=made-up-token")
            outside.flush()
            for text in [
                f"services: {{ dashboard: {{ image: x, env_file: {outside.name} }} }}",
                f"include: [{outside.name}]",
            ]:
                self.assertIn("no such file", self.start(text))


class Contained(unittest.TestCase):
    def contain(self, service=None, **more):
        app = {
            "name": "x",
            "services": {
                "dashboard": {
                    "command": None,
                    "image": "x",
                    "ports": [{"target": 8080, "published": "880"}],
                    **(service or {}),
                }
            },
            **more,
        }
        return running_app.contain(copy.deepcopy(app), "/change")

    def test_nothing_is_published_and_every_network_is_cut_off(self):
        app = self.contain(
            {"networks": {"outside": None}},
            networks={"outside": {"name": "host", "external": True}, "default": {"driver": "host"}},
            volumes={"data": {"driver_opts": {"type": "none", "o": "bind", "device": "/"}}},
        )
        self.assertNotIn("ports", app["services"]["dashboard"])
        self.assertEqual(app["networks"], {"outside": running_app.CUT_OFF, "default": running_app.CUT_OFF})
        self.assertEqual(app["volumes"], {"data": {}})

    def test_what_the_app_uses_is_kept(self):
        service = {
            "build": {"context": "/change/backend", "dockerfile": "Dockerfile", "args": {"VERSION": "1"}},
            "security_opt": ["no-new-privileges"],
            "volumes": [{"type": "volume", "source": "data", "target": "/data"}],
            "restart": "unless-stopped",
            "cap_drop": ["ALL"],
            "tmpfs": ["/scratch"],
        }
        kept = self.contain(service)["services"]["dashboard"]
        self.assertEqual({name: kept[name] for name in service}, service)

    def test_a_service_may_only_share_the_network_of_another_one(self):
        shares = {"image": "x", "network_mode": "service:dashboard"}
        kept = self.contain(services={"dashboard": {"image": "x"}, "beside": shares})
        self.assertEqual(kept["services"]["beside"], shares)

    def test_an_image_that_is_already_built_is_not_built_again_at_the_start(self):
        self.assertNotIn("pull_policy", self.contain({"pull_policy": "build"})["services"]["dashboard"])

    def test_whatever_reaches_this_machine_is_refused(self):
        for service in [
            {"privileged": True},
            {"network_mode": "host"},
            {"network_mode": "bridge"},
            {"network_mode": "container:runner"},
            {"network_mode": "service:the-check"},
            {"pid": "host"},
            {"cap_add": ["SYS_ADMIN"]},
            {"devices": ["/dev/sda"]},
            {"volumes": [{"type": "bind", "source": "/", "target": "/host"}]},
            {"security_opt": ["no-new-privileges", "seccomp=unconfined"]},
            {"secrets": [{"source": "key"}]},
            {"provider": {"type": "anything"}},
            {"post_start": [{"command": ["x"], "privileged": True}]},
            {"build": {"context": "/", "dockerfile": "Dockerfile"}},
            {"build": {"context": "/change/../home", "dockerfile": "Dockerfile"}},
            {"build": {"context": "/change/backend", "dockerfile": "/proc/1/environ"}},
            {"build": {"context": "/change/backend", "dockerfile": "Dockerfile", "network": "host"}},
        ]:
            with self.subTest(service), self.assertRaisesRegex(running_app.AppFailed, "dashboard"):
                self.contain(service)


if __name__ == "__main__":
    unittest.main()
