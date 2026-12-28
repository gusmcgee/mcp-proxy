"""Starts the whole app the way a person would, and breaks it. It replaces one that's being tried out on this machine."""
import json
import os
import re
import shlex
import subprocess
import sys
import unittest
from pathlib import Path
from urllib.request import Request, urlopen

TRY = Path(__file__).resolve().parent.parent / "try.py"
START = "python3 test-servers/try.py start"
# What the real app's database is stored in.
REAL_VOLUME = "mcp-proxy_postgres"


def run(*command, **environment):
    """Return the exit code and everything it printed."""
    done = subprocess.run(
        command, env={**os.environ, **environment}, stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
    )
    return done.returncode, done.stdout


def try_it(command, **environment):
    # An optimized build would take minutes longer.
    return run(sys.executable, TRY, command, PROFILE="dev", **environment)


def docker(*arguments):
    code, output = run("docker", *arguments)
    if code:
        raise AssertionError(f"docker {shlex.join(arguments)}: {output}")
    return output.split()


def api(dashboard, path, body=None, cookie=""):
    """Ask what the dashboard's page would ask. Return the answer's status, its text and the cookie that it sets."""
    request = Request(f"{dashboard}/api/{path}", body and json.dumps(body).encode(), {
        "Content-Type": "application/json", "Cookie": cookie, "Origin": dashboard,
    })
    with urlopen(request, timeout=30) as response:
        return response.status, response.read().decode(), response.headers.get("Set-Cookie", "").partition(";")[0]


def call(url, authorization, tool, text):
    """Call a tool as an app on the newest version of MCP would, and return the answer."""
    meta = {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1.0.0"},
        "io.modelcontextprotocol/clientCapabilities": {"elicitation": {"form": {}}},
    }
    parameters = {"name": tool, "arguments": {"text": text}, "_meta": meta}
    message = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": parameters}
    request = Request(url, json.dumps(message).encode(), {
        "Accept": "application/json, text/event-stream", "Authorization": authorization, "Content-Type": "application/json",
        "Mcp-Protocol-Version": "2026-07-28", "Mcp-Method": "tools/call", "Mcp-Name": tool,
    })
    with urlopen(request, timeout=30) as response:
        return response.read().decode()


class TryItOut(unittest.TestCase):
    def test_it_starts_says_what_broke_and_leaves_nothing_behind(self):
        # If `stop` were wrong, this test would delete it.
        self.assertNotIn(REAL_VOLUME, docker("volume", "ls", "--quiet"), "the real app has its data on this machine")
        docker("volume", "create", REAL_VOLUME)
        self.addCleanup(docker, "volume", "rm", "--force", REAL_VOLUME)
        self.addCleanup(try_it, "stop")

        code, output = try_it("start")
        self.assertEqual(code, 0, output)
        command = shlex.split(re.search(r"^ *(claude mcp add --transport http .*)$", output, re.M)[1])
        url, option, header = command[-3:]
        name, _, authorization = header.partition(": ")
        self.assertEqual([option, name], ["--header", "Authorization"])
        call(url, authorization, "work__send", "to a colleague")
        call(url, authorization, "home__send", "to a friend")
        with urlopen(re.search(r"http://\S+/record", output)[0], timeout=30) as record:
            calls = [(seen["account"], seen["text"]) for seen in json.load(record) if seen.get("method") == "tools/call"]
        self.assertEqual(calls, [("work", "to a colleague"), ("home", "to a friend")])

        dashboard = re.search(r"http://localhost:8810\b", output)[0]
        with urlopen(dashboard, timeout=30) as page:
            self.assertIn("<title>mcp-proxy</title>", page.read().decode())
        self.assertEqual(json.loads(api(dashboard, "state")[1]), {"state": "first_visit"})
        one_time = re.search(r"one-time code\W+(\w{20})\b", output)[1]
        status, _, cookie = api(dashboard, "password", {"code": one_time, "password": "made-up password"})
        self.assertEqual(status, 204)
        self.assertEqual(json.loads(api(dashboard, "state", cookie=cookie)[1]), {"state": "signed_in"})

        label = "label=com.docker.compose.project=mcp-proxy-try"
        service = "label=com.docker.compose.service="
        # Only the dashboard's web server may ask the backend at port 8001.
        published = re.findall(r"(\S+):(\d+)->(\d+)/", " ".join(docker("ps", "--filter", label, "--format", "{{.Ports}}")))
        self.assertEqual({host for host, _, _ in published}, {"127.0.0.1"})
        self.assertEqual({port for _, port, _ in published}, {"8810", "8811", "8812", "8813"})
        self.assertNotIn("8001", {inner for _, _, inner in published})

        # The server to add on the page. It asks before it deletes, and wants no sign-in. The backend finds it by this name.
        self.assertIn("Delete a draft?", call("http://127.0.0.1:8813/mcp", "", "delete", "a draft"))
        ask = "fetch('http://open-server:8000/deleted').then((answer) => answer.text()).then(console.log)"
        neighbor = docker("ps", "--quiet", "--filter", label, "--filter", f"{service}test-server")
        self.assertEqual(docker("exec", *neighbor, "node", "-e", ask), ["[]"])

        code, output = try_it("check")
        self.assertEqual(code, 0, output)
        for part in ("postgres", "backend", "dashboard", "test-server", "open-server"):
            self.assertRegex(output, rf"(?m)^{part} +running$")

        docker("stop", *docker("ps", "--quiet", "--filter", label, "--filter", f"{service}dashboard"))
        code, output = try_it("check")
        self.assertEqual(code, 1, output)
        self.assertRegex(output, r"(?m)^dashboard +not running: Exited")
        self.assertIn(START, output)

        docker("stop", *docker("ps", "--quiet", "--filter", label, "--filter", f"{service}backend"))
        code, output = try_it("check")
        self.assertEqual(code, 1, output)
        self.assertRegex(output, r"(?m)^backend +not running: Exited")
        self.assertRegex(output, r"(?m)^postgres +running$")
        self.assertIn("listening on", output, "the backend's last log lines are missing")
        self.assertIn(START, output)

        code, output = try_it("stop")
        self.assertEqual(code, 0, output)
        self.assertEqual(docker("ps", "--all", "--quiet", "--filter", label), [])
        self.assertEqual(docker("volume", "ls", "--quiet", "--filter", label), [])
        self.assertIn(REAL_VOLUME, docker("volume", "ls", "--quiet"))
        code, output = try_it("check")
        self.assertEqual(code, 1, output)
        self.assertRegex(output, r"(?m)^backend +not started$")

    def test_it_says_if_docker_is_not_running(self):
        for command in ("start", "check", "stop"):
            code, output = try_it(command, DOCKER_HOST="unix:///nowhere")
            self.assertEqual(code, 1, output)
            self.assertIn("Docker isn't running", output)


if __name__ == "__main__":
    unittest.main()
