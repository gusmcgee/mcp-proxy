"""Starts, updates and breaks the app the way a person would. Its data and its names are its own, so it never touches the real one."""
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parent.parent.parent
PROJECT = "mcp-proxy-test"
VOLUME = f"{PROJECT}_postgres"
LABEL = f"label=com.docker.compose.project={PROJECT}"
DASHBOARD = "http://localhost:8820"
START = "python3 app.py start"
PASSWORD = "made-up password"


def run(*command, umask=-1, **environment):
    """Return the exit code and everything it printed."""
    done = subprocess.run(
        command, env={**os.environ, **environment}, stdin=subprocess.DEVNULL, umask=umask,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
    )
    return done.returncode, done.stdout


def docker(*arguments):
    code, output = run("docker", *arguments)
    if code:
        raise AssertionError(f"docker {' '.join(arguments)}: {output}")
    return output.split()


def container(part):
    return docker("ps", "--all", "--quiet", "--filter", LABEL, "--filter", f"label=com.docker.compose.service={part}")[0]


def clean_up():
    if containers := docker("ps", "--all", "--quiet", "--filter", LABEL):
        docker("rm", "--force", *containers)
    for kind in ("network", "volume"):
        if found := docker(kind, "ls", "--quiet", "--filter", LABEL):
            docker(kind, "rm", *found)


def api(path, body=None):
    """Ask what the dashboard's page would ask. A refusal raises an error."""
    headers = {"Content-Type": "application/json", "Origin": DASHBOARD}
    with urlopen(Request(f"{DASHBOARD}/api/{path}", body and json.dumps(body).encode(), headers), timeout=30) as response:
        return response.read().decode()


def page():
    with urlopen(DASHBOARD, timeout=30) as response:
        return response.read().decode()


class TheApp(unittest.TestCase):
    def setUp(self):
        clean_up()
        self.addCleanup(clean_up)
        everything = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, everything)
        self.data, self.newer = everything / "data", everything / "newer"
        self.data.mkdir()
        # An optimized build would take minutes longer.
        settings = {"dashboard_port": 8820, "app_port": 8821, "profile": "dev"}
        (self.data / "settings.json").write_text(json.dumps(settings))

    def app(self, command, code=ROOT, **options):
        own = {"MCP_PROXY_PROJECT": PROJECT, "MCP_PROXY_FOLDER": str(self.data)}
        return run(sys.executable, code / "app.py", command, **own, **options)

    def works(self, command, **options):
        code, output = self.app(command, **options)
        self.assertEqual(code, 0, output)
        return output

    def fails(self, command, **options):
        code, output = self.app(command, **options)
        self.assertEqual(code, 1, output)
        return output

    def update(self, file, old, new):
        """Get a newer version, which differs in this."""
        shutil.rmtree(self.newer, ignore_errors=True)
        shutil.copytree(ROOT, self.newer, ignore=shutil.ignore_patterns(".git", "target", "node_modules"))
        text = (self.newer / file).read_text()
        self.assertIn(old, text)
        (self.newer / file).write_text(text.replace(old, new))
        return self.newer

    def set_password(self, output):
        one_time = re.search(r"one-time code\b.* (\w{20})\b", output)[1]
        api("password", {"code": one_time, "password": PASSWORD})

    def password_works(self):
        self.assertEqual(json.loads(api("state")), {"state": "signed_out"})
        api("session", {"password": PASSWORD})

    def test_everything_is_still_there_after_a_stop_and_an_update(self):
        # On some computers, new files can be read by nobody else, but the backend has a user number of its own.
        output = self.works("start", umask=0o077)
        self.assertIn(DASHBOARD, output)
        self.assertEqual(stat.S_IMODE(self.data.stat().st_mode), 0o700)
        key = (self.data / "key").read_bytes()
        self.assertEqual(len(key), 32)
        self.set_password(output)
        published = re.findall(r"(\S+):(\d+)->", " ".join(docker("ps", "--filter", LABEL, "--format", "{{.Ports}}")))
        self.assertEqual(sorted(published), [("127.0.0.1", "8820"), ("127.0.0.1", "8821")])
        output = self.works("check")
        for part in ("postgres", "backend", "dashboard"):
            self.assertRegex(output, rf"(?m)^{part} +running$")

        self.works("stop")
        # No logs, because those would look as if something had failed.
        parts = "postgres   stopped\nbackend    stopped\ndashboard  stopped\n"
        self.assertEqual(self.fails("check"), f"{parts}\nThis starts everything again and keeps your data: {START}\n")
        output = self.works("start")
        self.password_works()
        self.assertNotIn("one-time code", output, "it has been used")

        # A part that crashes comes back by itself, as all of them do when the computer starts.
        docker("exec", container("dashboard"), "kill", "1")
        deadline = time.monotonic() + 30
        while docker("inspect", "--format", "{{.RestartCount}} {{.State.Health.Status}}", container("dashboard")) != ["1", "healthy"]:
            self.assertLess(time.monotonic(), deadline, "it stays down")
            time.sleep(0.2)

        code, output = run(sys.executable, ROOT / "test-servers/try.py", "stop")
        self.assertEqual(code, 0, output)
        self.works("check")

        newer = self.update("dashboard/index.html", "<title>mcp-proxy</title>", "<title>newer</title>")
        self.works("start", code=newer)
        self.assertIn("<title>newer</title>", page())
        self.password_works()
        self.assertEqual((self.data / "key").read_bytes(), key)

    def test_the_code_that_it_prints_still_works_after_a_reset(self):
        self.set_password(self.works("start"))
        docker("exec", container("backend"), "backend", "reset-password")
        self.set_password(self.works("start"))
        self.password_works()

    def test_it_never_makes_a_second_key_for_the_same_data(self):
        self.set_password(self.works("start"))
        for name in ("key", "database-password"):
            with self.subTest(name):
                file, away = self.data / name, self.data / "away"
                file.rename(away)
                output = self.fails("start")
                self.assertIn(str(file), output)
                self.assertFalse(file.exists())
                away.rename(file)
                self.works("start")
                self.password_works()

        # The same as another Docker, such as Podman beside Docker Desktop: the database isn't there.
        clean_up()
        for command in ("start", "check"):
            self.assertIn("database with your logins isn't", self.fails(command))
        self.assertEqual(docker("volume", "ls", "--quiet", "--filter", LABEL), [])

    def test_it_says_when_a_new_version_does_not_come_up(self):
        self.set_password(self.works("start"))

        output = self.fails("start", code=self.update("dashboard/Dockerfile", "RUN npx vite build", "RUN exit 1"))
        self.assertIn("still running", output)
        self.password_works()

        output = self.fails("start", code=self.update("dashboard/Caddyfile", "file_server", "made_up_word"))
        self.assertIn("didn't come up", output)
        self.assertIn(START, output)
        self.assertRegex(output, r"(?m)^dashboard +not running: Restarting")
        self.assertIn("made_up_word", output, "the dashboard's log is missing")

        self.works("start")
        self.password_works()

    def test_it_says_if_docker_is_not_running(self):
        for command in ("start", "check", "stop"):
            self.assertIn("Docker isn't running", self.fails(command, DOCKER_HOST="unix:///nowhere"))


if __name__ == "__main__":
    unittest.main()
