#!/usr/bin/env -S uv run --script
"""Try the app out with a test server and made-up logins. It isn't part of the app, and never touches the real one.

Usage: try.py start    Start everything from nothing.
       try.py check    Say which part isn't running, and what to do.
       try.py stop     Stop everything and delete its data. The images stay, so the next start is quick.
                       docs/running.md has the command that frees their space.
"""
import json
import os
import re
import secrets
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
from app import use_docker

START = "uv run test-servers/try.py start"
FOLDER = Path(tempfile.gettempdir()) / "mcp-proxy-try"
PARTS = ("postgres", "backend", "dashboard", "test-server", "open-server")
APP_PORT = 8811
DASHBOARD_PORT = 8810
ADDRESS = f"http://localhost:{APP_PORT}"
# These open nothing but the test server. They stay the same, so an app that was added once still works after another start.
APP_KEY = "made-up-key-app"
KEYS = {account: f"made-up-key-{account}" for account in ("work", "home")}
SETTINGS = {
    "APP_PORT": str(APP_PORT),
    "PUBLIC_ADDRESS": ADDRESS,
    # Nothing stands in front of it here, so the port that it's published on is the one that browsers use.
    "DASHBOARD_PORT": str(DASHBOARD_PORT),
    "DASHBOARD_HOST_PORT": str(DASHBOARD_PORT),
    "KEY_FILE": str(FOLDER / "key"),
    # Compose wants one for every command, but only `start` uses it.
    "DATABASE_PASSWORD": secrets.token_hex(16),
    "ACCOUNTS": json.dumps({key: account for account, key in KEYS.items()}),
}


def compose(*arguments, **options):
    files = ["--file", "compose.yaml", "--file", "test-servers/compose.yaml"]
    return subprocess.run(
        ["docker", "compose", "--project-name", "mcp-proxy-try", "--project-directory", ".", *files, *arguments],
        cwd=ROOT, env={**os.environ, **SETTINGS}, text=True, **options,
    )


def build(name, folder, *arguments):
    """Return whether it worked. Compose has no way to build behind a proxy on this machine that every version accepts."""
    # Podman needs `--load`, because Docker's builder runs in a container of its own there.
    # Without a value, PROFILE is passed on only if it's set here.
    command = ["docker", "build", "--load", "--tag", f"mcp-proxy-try-{name}", "--build-arg", "PROFILE", *arguments]
    # Podman refuses this, but a proxy on this machine can't be reached without it.
    if os.environ.get("HTTPS_PROXY"):
        command += ["--network", "host", "--build-arg", "HTTPS_PROXY"]
    if certificates := os.environ.get("NODE_EXTRA_CA_CERTS"):
        command.append(f"--secret=id=ca,src={certificates}")
    return subprocess.run([*command, folder], cwd=ROOT).returncode == 0


def delete():
    """Return whether everything of an earlier start but the images is gone."""
    if compose("down", "--volumes", "--remove-orphans").returncode:
        return False
    shutil.rmtree(FOLDER, ignore_errors=True)
    return True


def start():
    # First, so that a build that fails leaves what runs alone.
    built = build("backend", "backend") and build("seed", "backend", "--target", "seed")
    built = built and build("dashboard", "dashboard") and build("test-server", "test-servers")
    if not built or not delete():
        return 1
    # Nobody else can open the folder. The backend's own user number has to be able to read the file.
    FOLDER.mkdir(mode=0o700)
    (FOLDER / "key").write_bytes(secrets.token_bytes(32))
    setup = {
        "logins": [{"label": label, "url": "http://test-server:8000/mcp", "key": key} for label, key in KEYS.items()],
        "profiles": [{"id": "try", "logins": list(KEYS), "key": APP_KEY}],
    }
    if compose("up", "--no-build", "--detach", "--wait").returncode:
        return check()
    if compose("run", "--rm", "--no-TTY", "--no-deps", "seed", input=json.dumps(setup)).returncode:
        return 1
    log = compose("logs", "--no-log-prefix", "backend", stdout=subprocess.PIPE).stdout
    code = re.findall(r"The one-time code for the dashboard is (\w+)", log)[-1]
    print(f"""
Everything is running. The dashboard: http://localhost:{DASHBOARD_PORT}

To set its password, use this one-time code: {code}
A test server to add there: http://open-server:8000/mcp

There's also a profile with two made-up accounts. This adds it to Claude Code:

  claude mcp add --transport http mcp-proxy-try {ADDRESS}/p/try/mcp --header "Authorization: Bearer {APP_KEY}"

Then ask Claude Code to send one message from work and one from home.
Which account each of them really used: http://127.0.0.1:8812/record

If something doesn't work:      uv run test-servers/try.py check
To stop it and delete its data: uv run test-servers/try.py stop
docs/running.md says how to free the disk space that the images keep after that.""")
    return 0


def state(part):
    if part is None:
        return "not started"
    if part["State"] != "running":
        return f"not running: {part['Status']}"
    return {"healthy": "running", "starting": "still starting"}.get(part["Health"], "running, but doesn't answer")


def check():
    listed = compose("ps", "--all", "--format", "json", stdout=subprocess.PIPE)
    if listed.returncode:
        return 1
    found = {part["Service"]: part for part in map(json.loads, listed.stdout.splitlines())}
    states = {name: state(found.get(name)) for name in PARTS}
    for name, now in states.items():
        print(f"{name:<13}{now}", flush=True)
        if name in found and now != "running":
            compose("logs", "--no-log-prefix", "--tail", "10", name)
    if set(states.values()) == {"running"}:
        return 0
    print(f"\nThis starts everything again from nothing: {START}")
    return 1


def stop():
    return 0 if delete() else 1


def main():
    commands = {"start": start, "check": check, "stop": stop}
    if len(sys.argv) != 2 or sys.argv[1] not in commands:
        return __doc__
    if not use_docker("mcp-proxy-try_postgres"):
        return f"Docker isn't running and neither is Podman, or the command `docker` isn't installed. Start one, and then everything: {START}"
    return commands[sys.argv[1]]()


if __name__ == "__main__":
    sys.exit(main())
