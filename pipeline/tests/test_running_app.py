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

ROOT = Path(__file__).parents[2]
sys.path.insert(0, str(ROOT / "pipeline"))
import running_app

CONFIG = json.loads((ROOT / "pipeline/config.json").read_text())
KEY = Path("/made-up/key")


def docker(*arguments):
    return subprocess.run(["docker", *arguments], check=True, capture_output=True, text=True).stdout


class Case(unittest.TestCase):
    def assert_nothing_left(self):
        label = f"label=com.docker.compose.project={running_app.PROJECT}"
        for kind in (["ps", "--all"], ["volume", "ls"], ["network", "ls"]):
            self.assertEqual(docker(*kind, "--quiet", "--filter", label), "", kind)


class RealApp(Case):
    def script(self, text):
        done = running_app.try_script(CONFIG["browser"], text)
        return done.returncode, done.stdout

    def test_the_real_app_starts_cut_off_with_a_password_and_is_gone_afterwards(self):
        class Stop(Exception):
            """Something goes wrong while it runs."""

        with self.assertRaises(Stop), running_app.running(ROOT, CONFIG) as word:
            # The browser is signed in, at an address where it keeps the session's cookie.
            self.assertEqual(self.script("expect(await page.getByRole('button', { name: 'Sign out' }).isVisible(), 'signed in')")[0], 0)
            self.assertEqual(self.script("expect(false, 'the problem')"), (3, "expectation was false: the problem\n"))
            self.assertEqual(self.script("await page.getByText('Not there').click({ timeout: 100 })")[0], 1)
            code, output = self.script(f"await page.goto('{running_app.CHECK_PAGE}'); expect(await page.innerText('body') === '{word}', 'the word')")
            self.assertEqual(code, 0, output)
            # The servers that the reviewer is told about: one needs no sign-in, the other does.
            ask = f"Promise.all({json.dumps(running_app.SERVERS)}.map((url) => fetch(url, {{ method: 'POST' }}))).then((all) => console.log(all.map((one) => one.status === 401)))"
            self.assertEqual(docker("exec", f"{running_app.PROJECT}-test-server-1", "node", "-e", ask), "[ false, true ]\n")

            containers = docker("ps", "--quiet", "--filter", f"label=com.docker.compose.project={running_app.PROJECT}").split()
            self.assertGreaterEqual(len(containers), 6)
            networks = set()
            for container in json.loads(docker("inspect", *containers)):
                self.assertFalse(any(container["NetworkSettings"]["Ports"].values()), container["Name"])
                networks |= {network["NetworkID"] for network in container["NetworkSettings"]["Networks"].values()}
            networks = json.loads(docker("network", "inspect", *networks))
            self.assertEqual({network["Internal"] for network in networks}, {True})
            # This machine would otherwise be at the first address of each network.
            with socket.create_server(("0.0.0.0", 0)) as here:
                port = here.getsockname()[1]
                socket.create_connection(("127.0.0.1", port), 5).close()
                for network in networks:
                    machine = next(ipaddress.ip_network(network["IPAM"]["Config"][0]["Subnet"]).hosts())
                    reach = f"require('net').connect({port}, '{machine}').setTimeout(1000, () => process.exit(1)).on('error', () => process.exit(1)).on('connect', () => process.exit(0))"
                    for name in ("test-server", "the-check"):
                        reached = subprocess.run(["docker", "exec", f"{running_app.PROJECT}-{name}-1", "node", "-e", reach], capture_output=True)
                        self.assertEqual((reached.returncode, reached.stderr), (1, b""), machine)
            raise Stop
        self.assert_nothing_left()


class StandIn(Case):
    """Small apps that go wrong, made of nothing but the browser's image."""

    def start(self, text, **environment):
        with tempfile.TemporaryDirectory() as folder, mock.patch.dict(os.environ, environment):
            Path(folder, "compose.yaml").write_text(text)
            try:
                with running_app.running(folder, {**CONFIG, "app": ["compose.yaml"]}):
                    self.fail("it started")
            except running_app.AppFailed as error:
                return str(error)
            finally:
                self.assert_nothing_left()

    def service(self, script, more=""):
        return f"{{ image: '{CONFIG['browser']}', entrypoint: [node, -e, {json.dumps(script)}]{more} }}"

    def test_an_app_that_stops_is_the_changes_fault_and_its_log_says_why(self):
        # A container must not get the reviewers' token: not by name, and not if Compose reads the setting a second time.
        script = "console.log('it broke', process.env.ONCE, process.env.TWICE, process.env.CLAUDE_CODE_OAUTH_TOKEN); process.exit(1)"
        more = ", environment: { ONCE: '${CLAUDE_CODE_OAUTH_TOKEN:-none}', TWICE: '$${CLAUDE_CODE_OAUTH_TOKEN:-none}', CLAUDE_CODE_OAUTH_TOKEN: }"
        log = self.start(f"services: {{ dashboard: {self.service(script, more)} }}", CLAUDE_CODE_OAUTH_TOKEN="made-up-token")
        self.assertIn("it broke none ${CLAUDE_CODE_OAUTH_TOKEN:-none} undefined", log)

    def test_an_app_that_nobody_can_sign_in_to_does_not_count_as_running(self):
        serve = "require('http').createServer((_, answer) => answer.end('An empty page')).listen(8080)"
        say = "console.log('The one-time code for the dashboard is abc'); setInterval(() => {}, 1000)"
        log = self.start(f"services: {{ dashboard: {self.service(serve)}, backend: {self.service(say)} }}")
        self.assertIn("can't sign in", log)
        self.assertIn("An empty page", log)

    def test_an_app_that_does_not_build_is_the_changes_fault(self):
        with mock.patch.object(running_app, "read", return_value={"services": {"dashboard": {"build": {"context": "/nowhere"}}}}), \
                mock.patch.object(running_app, "contain", side_effect=lambda app, *_: app):
            self.assertIn("doesn't build", self.start(""))

    def test_compose_reads_nothing_outside_the_change(self):
        with tempfile.NamedTemporaryFile("w", suffix=".yaml") as outside:
            outside.write("TOKEN=made-up-token")
            outside.flush()
            for text in [f"services: {{ dashboard: {{ image: x, env_file: {outside.name} }} }}", f"include: [{outside.name}]"]:
                self.assertIn("no such file", self.start(text))


class Contained(unittest.TestCase):
    """What a change's Compose file may ask for. It could ask for this machine, where the reviewers' token is."""

    def contain(self, service=None, **more):
        app = {
            "name": "x", "services": {"dashboard": {"command": None, "image": "x", "ports": [{"target": 8080, "published": "880"}], **(service or {})}},
            "secrets": {"key": {"name": "x", "file": str(KEY)}}, **more,
        }
        return running_app.contain(copy.deepcopy(app), "/change", KEY)

    def test_nothing_is_published_and_every_network_is_cut_off(self):
        app = self.contain({"networks": {"outside": None}}, networks={"outside": {"name": "host", "external": True}, "default": {"driver": "host"}},
                           volumes={"data": {"driver_opts": {"type": "none", "o": "bind", "device": "/"}}})
        self.assertNotIn("ports", app["services"]["dashboard"])
        self.assertEqual(app["networks"], {"outside": running_app.CUT_OFF, "default": running_app.CUT_OFF})
        self.assertEqual(app["volumes"], {"data": {}})

    def test_what_the_app_uses_is_kept(self):
        service = {
            "build": {"context": "/change/backend", "dockerfile": "Dockerfile", "args": {"VERSION": "1"}}, "security_opt": ["no-new-privileges"],
            "volumes": [{"type": "volume", "source": "data", "target": "/data"}], "restart": "unless-stopped", "cap_drop": ["ALL"],
        }
        kept = self.contain(service)["services"]["dashboard"]
        self.assertEqual({name: kept[name] for name in service}, service)

    def test_whatever_reaches_this_machine_is_refused(self):
        for service in [
            {"privileged": True}, {"network_mode": "host"}, {"pid": "host"}, {"cap_add": ["SYS_ADMIN"]}, {"devices": ["/dev/sda"]},
            {"volumes": [{"type": "bind", "source": "/", "target": "/host"}]}, {"security_opt": ["no-new-privileges", "seccomp=unconfined"]},
            {"provider": {"type": "anything"}}, {"post_start": [{"command": ["x"], "privileged": True}]},
            {"build": {"context": "/", "dockerfile": "Dockerfile"}}, {"build": {"context": "/change/../home", "dockerfile": "Dockerfile"}},
            {"build": {"context": "/change/backend", "dockerfile": "/proc/1/environ"}},
            {"build": {"context": "/change/backend", "dockerfile": "Dockerfile", "network": "host"}},
        ]:
            with self.subTest(service), self.assertRaisesRegex(running_app.AppFailed, "dashboard"):
                self.contain(service)
        for secret in [{"file": "/proc/1/environ"}, {"environment": "CLAUDE_CODE_OAUTH_TOKEN"}]:
            with self.subTest(secret), self.assertRaisesRegex(running_app.AppFailed, "key"):
                self.contain(secrets={"key": secret})


if __name__ == "__main__":
    unittest.main()
