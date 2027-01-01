import json
import unittest
from urllib.parse import urlencode, urlsplit
from urllib.request import Request, urlopen

from started import ROOT, Copy, docker

PARTS = [
    "backend",
    "dashboard",
    "localhost",
    "test-server",
    "open-server",
    "sign-in-server",
    "client-id-server",
    "seed",
]
TRY = Copy(
    "mcp-trunk-try",
    "test-servers/try.yaml",
    8810,
    PARTS,
)
PROFILE = "http://localhost:8811/p/try/mcp"
SERVER_PASSWORD = "made-up-key-password"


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


def calls_at(server):
    with urlopen(f"{server}/record", timeout=30) as record:
        return [(seen["account"], seen["text"]) for seen in json.load(record) if seen.get("method") == "tools/call"]


class TryItOut(unittest.TestCase):
    def signs_in_as_work(self, secret, server, name, **client):
        new = {"url": f"{server}/mcp", "name": name, "note": "", "profiles": ["try"], **client}
        page = TRY.api("sign-ins", new, secret)["go"]
        with urlopen(page, timeout=30) as shown:
            self.assertIn("Sign in as home", shown.read().decode())
        form = urlencode({"password": SERVER_PASSWORD, "press": "work"}).encode()
        with urlopen(page, form, timeout=30) as back:
            came_back = back.url
        self.assertTrue(came_back.startswith(f"{TRY.dashboard}/signed-in?"), came_back)
        finished = TRY.api("sign-ins/finish", {"query": urlsplit(came_back).query}, secret)
        TRY.api(f"sign-ins/{finished['keep']}/keep", {}, secret)
        call(PROFILE, "Bearer made-up-key-app", f"{name}__search", "the garden")
        self.assertEqual(calls_at(server), [("work", "the garden")])
        return finished["account"]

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
        TRY.works("up", "--wait", *(service for service in PARTS if service != "seed"))

        call(PROFILE, "Bearer made-up-key-app", "work__send", "to a colleague")
        call(PROFILE, "Bearer made-up-key-app", "home__send", "to a friend")
        self.assertEqual(calls_at("http://127.0.0.1:8812"), [("work", "to a colleague"), ("home", "to a friend")])

        self.assertIn("<title>MCP Trunk</title>", TRY.page())
        self.assertEqual(TRY.api("state"), {"state": "first_visit"})
        secret = TRY.set_password(TRY.works("logs", "backend"))
        self.assertEqual(TRY.api("state", secret=secret), {"state": "signed_in"})

        self.assertEqual({host for host, _, _ in TRY.published()}, {"127.0.0.1"})
        self.assertEqual({port for _, port, _ in TRY.published()}, {str(port) for port in range(8810, 8818)})
        self.assertNotIn(
            "8001",
            {inner for _, _, inner in TRY.published()},
            "only the dashboard's web server may ask the backend there",
        )

        sign_in_server, client_id_server = "http://localhost:8814", "http://localhost:8816"
        self.assertEqual(self.signs_in_as_work(secret, sign_in_server, "office"), "work@example.com")
        checked = TRY.api("logins/check", {"url": f"{client_id_server}/mcp"}, secret)
        self.assertEqual(checked["needs"], "own_client")
        client = {"id": "made-by-hand", "secret": "made-up-key-client-secret"}
        entered = json.dumps({**client, "callback": checked["callback"]}).encode()
        with urlopen(f"{client_id_server}/enter-app", entered, timeout=30):
            pass
        self.assertIsNone(self.signs_in_as_work(secret, client_id_server, "cottage", own_client=client))

        self.assertIn("Delete a draft?", call("http://127.0.0.1:8813/mcp", "", "delete", "a draft"))
        ask = "fetch('http://open-server:8000/deleted').then((answer) => answer.text()).then(console.log)"
        self.assertEqual(docker("exec", TRY.container("test-server"), "node", "-e", ask), "[]\n")

        self.assertIn("<title>MCP Trunk</title>", TRY.asks_localhost("localhost:8080"))
        on_this_computer = TRY.asks_localhost("localhost:8812")
        self.assertIn(" 502 ", on_this_computer, "the copy for trying things out reaches the real computer")

        TRY.works("down")
        docker("volume", "rm", *(f"mcp-trunk-try_{name}" for name in ("postgres", "key", "passwords", "localhost")))
        self.assertEqual((TRY.containers(), TRY.volumes()), ([], []))


if __name__ == "__main__":
    unittest.main()
