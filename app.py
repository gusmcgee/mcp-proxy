#!/usr/bin/env -S uv run --script
"""Run the app on your own computer. Its key and settings are in ~/.mcp-proxy, and its database is in a Docker volume.

Usage: app.py start    Start everything. With a newer copy of the code, this is the update.
       app.py check    Say which part isn't running, and what to do.
       app.py stop     Stop everything.

None of them deletes data. To only try the app out, with made-up accounts, use test-servers/try.py instead.
"""
import json
import os
import secrets
import shlex
import subprocess
import sys
from pathlib import Path
from urllib.request import ProxyHandler, build_opener

ROOT = Path(__file__).resolve().parent
START = "uv run app.py start"
PARTS = ("postgres", "backend", "dashboard")
# Tests set both, so that they never touch the real one.
PROJECT = os.environ.get("MCP_PROXY_PROJECT") or "mcp-proxy"
FOLDER = Path(os.environ.get("MCP_PROXY_FOLDER") or Path.home() / ".mcp-proxy")
VOLUME = f"{PROJECT}_postgres"
KEY = FOLDER / "key"
DATABASE_PASSWORD = FOLDER / "database-password"
SETTINGS = FOLDER / "settings.json"
# Says where Docker ran when the database was made. A computer can have several, such as Docker Desktop and Podman.
DATABASE_AT = FOLDER / "database-at"
DEFAULTS = {"dashboard_port": 8800, "app_port": 8801}


def settings():
    chosen = json.loads(SETTINGS.read_text()) if SETTINGS.exists() else {}
    return {"profile": "release", **DEFAULTS, **chosen}


def dashboard():
    return f"http://localhost:{settings()['dashboard_port']}"


def compose(*arguments, **options):
    now = settings()
    environment = {
        "APP_PORT": str(now["app_port"]),
        "PUBLIC_ADDRESS": f"http://localhost:{now['app_port']}",
        # Nothing stands in front of it here, so the port that it's published on is the one that browsers use.
        "DASHBOARD_PORT": str(now["dashboard_port"]),
        "DASHBOARD_HOST_PORT": str(now["dashboard_port"]),
        "KEY_FILE": str(KEY),
        # Compose wants one for every command, but only `start` uses it, and by then there is one.
        "DATABASE_PASSWORD": DATABASE_PASSWORD.read_text() if DATABASE_PASSWORD.exists() else "none yet",
    }
    return subprocess.run(
        ["docker", "compose", "--project-name", PROJECT, "--project-directory", ".", "--file", "compose.yaml", *arguments],
        cwd=ROOT, env={**os.environ, **environment}, text=True, **options,
    )


def build(name):
    """Return whether it worked. Compose has no way to build behind a proxy on this machine that every version accepts."""
    # Podman needs `--load`, because Docker's builder runs in a container of its own there.
    command = ["docker", "build", "--load", "--tag", f"{PROJECT}-{name}", "--build-arg", f"PROFILE={settings()['profile']}"]
    # Podman refuses this, but a proxy on this machine can't be reached without it.
    if os.environ.get("HTTPS_PROXY"):
        command += ["--network", "host", "--build-arg", "HTTPS_PROXY"]
    if certificates := os.environ.get("NODE_EXTRA_CA_CERTS"):
        command.append(f"--secret=id=ca,src={certificates}")
    return subprocess.run([*command, name], cwd=ROOT).returncode == 0


def read(*command):
    """What it prints, or None if it fails or isn't installed."""
    try:
        done = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    except FileNotFoundError:
        return None
    return done.stdout if done.returncode == 0 else None


def places():
    """Where something that answers to `docker` may run. Nothing stands for the place where `docker` looks by itself."""
    yield ""
    if os.environ.get("DOCKER_HOST") or os.environ.get("DOCKER_CONTEXT"):
        return
    # Docker Desktop, OrbStack and others each have one of these. One on another computer is only for whoever asks for it.
    for place in (read("docker", "context", "ls", "--format", "{{.DockerEndpoint}}") or "").splitlines():
        if place.startswith("unix://"):
            yield place
    # Podman on a Mac, where it runs in a machine of its own, and then on Linux.
    for command in (
        ("podman", "machine", "inspect", "--format", "{{.ConnectionInfo.PodmanSocket.Path}}"),
        ("podman", "info", "--format", "{{.Host.RemoteSocket.Path}}"),
    ):
        if path := (read(*command) or "").strip():
            yield path if path.startswith("unix://") else f"unix://{path}"


def volumes(*docker):
    return subprocess.run([*docker, "volume", "ls", "--quiet"], stdout=subprocess.PIPE, text=True, check=True).stdout.split()


def use_docker(volume):
    """Make every `docker` command go to one that runs, if possible to the one with this volume. Return whether one runs."""
    running = []
    for place in dict.fromkeys(places()):
        docker = ["docker", "--host", place] if place else ["docker"]
        if read(*docker, "info") is None:
            continue
        running.append(place)
        if volume in volumes(*docker):
            running = [place]
            break
    if running and running[0]:
        os.environ["DOCKER_HOST"] = running[0]
        print(f"Using what runs at {running[0]}. For `docker` commands of your own: export DOCKER_HOST={shlex.quote(running[0])}", flush=True)
    return bool(running)


def make(file, content, mode):
    """Make the file if it isn't there. It appears whole or not at all, because half a key would count as one."""
    if file.exists():
        return
    unfinished = file.with_name(f"{file.name}.unfinished")
    unfinished.write_bytes(content)
    unfinished.chmod(mode)
    unfinished.rename(file)


def missing():
    """What the database can't be opened without, if there's a database already."""
    if VOLUME not in volumes("docker"):
        return []
    return [str(file) for file in (KEY, DATABASE_PASSWORD) if not file.is_file()]


def start():
    if gone := missing():
        return f"""{' and '.join(gone)} can't be found, but the database with your logins is still there.
Nothing else opens it, and a new one would make every saved login useless, so nothing was started.
Put the file back, for example from a backup, and start again. If it's lost for good, docs/running.md says how to begin from nothing."""
    # First, so that a build that fails leaves what runs alone.
    if not (build("backend") and build("dashboard")):
        return "\nThis version can't be built, for the reason above. If the app was running, it's still running as before."
    FOLDER.mkdir(mode=0o700, parents=True, exist_ok=True)
    FOLDER.chmod(0o700)
    # The backend's own user number has to be able to read the key. Nobody else can open the folder.
    make(KEY, secrets.token_bytes(32), 0o644)
    make(DATABASE_PASSWORD, secrets.token_hex(32).encode(), 0o600)
    make(SETTINGS, json.dumps(DEFAULTS, indent=2).encode(), 0o600)
    if compose("up", "--no-build", "--detach", "--remove-orphans", "--wait").returncode:
        print(flush=True)
        show()
        return f"""
This version didn't come up. Your data is still there. The reason is in the lines above.
If another program uses the same port, stop that, or put another port in {SETTINGS}. Then: {START}"""
    DATABASE_AT.write_text(read("docker", "context", "inspect", "--format", "{{.Endpoints.docker.Host}}") or "an unknown place")
    print(f"\nEverything is running. The dashboard: {dashboard()}")
    # Past a proxy that's set on this computer, because that can't reach the app.
    with build_opener(ProxyHandler({})).open(f"{dashboard()}/api/state", timeout=30) as answer:
        first_visit = json.load(answer)["state"] == "first_visit"
    if not first_visit:
        return 0
    # There's no password yet, so this takes nothing away. It prints a new code, because the one in the log may be outdated.
    print("It has no password yet. This sets one:", flush=True)
    return compose("exec", "--no-TTY", "backend", "backend", "reset-password").returncode


def state(part):
    if part is None:
        return "not started"
    # Docker starts a part again when it crashes, so one that stays down was stopped by someone.
    if part["State"] == "exited":
        return "stopped"
    if part["State"] != "running":
        return f"not running: {part['Status']}"
    return {"healthy": "running", "starting": "still starting"}.get(part["Health"], "running, but doesn't answer")


def show():
    """Say how each part is, with the log of each that has a problem. Return whether all of them run."""
    listed = compose("ps", "--all", "--format", "json", stdout=subprocess.PIPE)
    if listed.returncode:
        return False
    found = {part["Service"]: part for part in map(json.loads, listed.stdout.splitlines())}
    states = {name: state(found.get(name)) for name in PARTS}
    for name, now in states.items():
        print(f"{name:<11}{now}", flush=True)
        if name in found and now not in ("running", "stopped"):
            compose("logs", "--no-log-prefix", "--tail", "10", name)
    return set(states.values()) == {"running"}


def check():
    if not show():
        return f"\nThis starts everything again and keeps your data: {START}"
    print(f"\nThe dashboard: {dashboard()}")
    return 0


def stop():
    return compose("stop").returncode


def main():
    commands = {"start": start, "check": check, "stop": stop}
    if len(sys.argv) != 2 or sys.argv[1] not in commands:
        return __doc__
    if not use_docker(VOLUME):
        return f"Docker isn't running and neither is Podman, or the command `docker` isn't installed. Start one, and then the app: {START}"
    if DATABASE_AT.exists() and VOLUME not in volumes("docker"):
        return f"""The database with your logins isn't in the Docker or Podman that runs now, so nothing was done.
It was made in the one at {DATABASE_AT.read_text().strip()}. Start that one, and then the app: {START}
If the database is lost for good, docs/running.md says how to begin from nothing."""
    return commands[sys.argv[1]]()


if __name__ == "__main__":
    sys.exit(main())
