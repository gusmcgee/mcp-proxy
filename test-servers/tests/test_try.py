import json
import unittest
from urllib.request import Request, urlopen

from started import ROOT, Copy, docker

TRY = Copy(
    "mcp-proxy-try",
    "test-servers/try.yaml",
    8810,
    ["backend", "dashboard", "localhost", "test-server", "open-server", "seed"],
)
PROFILE = "http://localhost:8811/p/try/mcp"


def call(url, authorization, tool, text):
    meta = {
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1.0.0"},
        "io.modelcontextprotocol/clientCapabilities": {"elicitation": {"form": {}}},
    }
    parameters = {"name": tool, "arguments": {"text": text}, "_meta": meta}
    message = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": parameters}
    request = Request(
        url,
        json.dumps(message).encode(),
        {
            "Accept": "application/json, text/event-stream",
            "Authorization": authorization,
            "Content-Type": "application/json",
            "Mcp-Protocol-Version": "2026-07-28",
            "Mcp-Method": "tools/call",
            "Mcp-Name": tool,
        },
    )
    with urlopen(request, timeout=30) as response:
        return response.read().decode()


class TryItOut(unittest.TestCase):
    def test_everything_in_it_has_a_name_of_its_own(self):
        app = json.loads(docker("compose", "--file", ROOT / TRY.file, "config", "--format", "json"))
        self.assertEqual(app["name"], TRY.project)
        for kind in ("volumes", "networks"):
            for name, made in app[kind].items():
                self.assertEqual(made["name"], f"{TRY.project}_{name}")

    def test_every_start_brings_up_two_accounts_and_two_test_servers(self):
        TRY.works("down", "--volumes")
        self.addCleanup(TRY.works, "down", "--volumes")
        for _ in range(2):
            TRY.works("up", "--detach")
            self.assertEqual(docker("wait", TRY.container("seed")), "0\n", TRY.works("logs", "seed"))
        TRY.works("up", "--wait", "dashboard", "localhost", "test-server", "open-server")

        call(PROFILE, "Bearer made-up-key-app", "work__send", "to a colleague")
        call(PROFILE, "Bearer made-up-key-app", "home__send", "to a friend")
        with urlopen("http://127.0.0.1:8812/record", timeout=30) as record:
            calls = [
                (seen["account"], seen["text"]) for seen in json.load(record) if seen.get("method") == "tools/call"
            ]
        self.assertEqual(calls, [("work", "to a colleague"), ("home", "to a friend")])

        self.assertIn("<title>mcp-proxy</title>", TRY.page())
        self.assertEqual(TRY.api("state"), {"state": "first_visit"})
        secret = TRY.set_password(TRY.works("logs", "backend"))
        self.assertEqual(TRY.api("state", secret=secret), {"state": "signed_in"})

        self.assertEqual({host for host, _, _ in TRY.published()}, {"127.0.0.1"})
        self.assertEqual({port for _, port, _ in TRY.published()}, {"8810", "8811", "8812", "8813"})
        self.assertNotIn(
            "8001",
            {inner for _, _, inner in TRY.published()},
            "only the dashboard's web server may ask the backend there",
        )

        self.assertIn("Delete a draft?", call("http://127.0.0.1:8813/mcp", "", "delete", "a draft"))
        ask = "fetch('http://open-server:8000/deleted').then((answer) => answer.text()).then(console.log)"
        self.assertEqual(docker("exec", TRY.container("test-server"), "node", "-e", ask), "[]\n")

        self.assertIn("<title>mcp-proxy</title>", TRY.asks_localhost("localhost:8080"))
        on_this_computer = TRY.asks_localhost("localhost:8812")
        self.assertIn(" 502 ", on_this_computer, "the copy for trying things out reaches the real computer")

        TRY.works("down")
        docker("volume", "rm", *(f"mcp-proxy-try_{name}" for name in ("postgres", "key", "passwords", "localhost")))
        self.assertEqual((TRY.containers(), TRY.volumes()), ([], []))


if __name__ == "__main__":
    unittest.main()
