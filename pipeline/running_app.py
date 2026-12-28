"""Run a change's whole app where it can reach neither the internet nor the machine it runs on, but a browser can reach it."""
import json
import os
import re
import secrets
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path

HERE = Path(__file__).resolve().parent
# What reads the change's Compose files.
COMPOSE = "docker:29-cli@sha256:cc8dfc3346c62e18fef4a763004e6a4a09edbe23c2796b5a531bc416fea27439"
PROJECT = "pipeline"
# The browser joins the network of the dashboard's container. At any other name than localhost, browsers want https before
# they keep the session's cookie.
NETWORK = f"container:{PROJECT}-dashboard-1"
ADDRESS = "http://localhost:8080/"
CHECK_PAGE = "http://localhost:8099/"
# The same every time, so a reviewer's script can sign in to another copy of the app. It opens nothing real.
PASSWORD = "made-up password"
# On the app's network: one that needs no sign-in, and one that does.
SERVERS = ("http://open-server:8000/mcp", "http://test-server:8000/mcp")
# What a service may set. Everything else is refused, because Compose can hand a container the whole machine.
ALLOWED = {"build", "cap_drop", "command", "depends_on", "entrypoint", "environment", "healthcheck", "image", "init", "networks",
           "read_only", "restart", "secrets", "security_opt", "volumes"}
# No way to the internet, and none to the machine, which otherwise has an address on every network.
CUT_OFF = {"internal": True, "driver_opts": {"com.docker.network.bridge.gateway_mode_ipv4": "isolated"}}


class AppFailed(Exception):
    """The change's app doesn't build, doesn't start or can't be used."""


def docker(*args):
    # Compose fills in settings from here, and the change decides which. The reviewers' token is one of them.
    known = {name: os.environ[name] for name in ("PATH", "HOME", "DOCKER_HOST", "HTTPS_PROXY") if name in os.environ}
    return subprocess.run(["docker", *args], capture_output=True, text=True, errors="replace", env=known)


def read(repo, files, key):
    """What the change's Compose files say, with every setting filled in.

    They can name any other file to read, such as one with the reviewers' token. So this happens where only the change is.
    """
    settings = {
        "PUBLIC_ADDRESS": "http://localhost", "DASHBOARD_PORT": "8080", "KEY_FILE": key, "DATABASE_PASSWORD": secrets.token_hex(16),
        "ACCOUNTS": json.dumps({secrets.token_hex(8): "work"}),
    }
    done = docker(
        "run", "--rm", "--network", "none", "--volume", f"{repo}:{repo}:ro", "--workdir", str(repo),
        *(f"--env={name}={value}" for name, value in settings.items()), "--entrypoint", "docker", COMPOSE,
        "compose", *(f"--file={file}" for file in files), "--project-directory", ".", "config", "--format", "json",
    )
    if done.returncode == 125:
        raise RuntimeError(f"Compose doesn't run: {done.stderr[-1000:]}")
    if done.returncode:
        raise AppFailed(f"Compose can't read {' and '.join(files)}:\n{done.stderr[-3000:]}")
    return json.loads(done.stdout)


def contain(app, repo, key):
    """The same app, with nothing published and no way out. Refuses what would reach the machine it runs on."""
    for name, service in app["services"].items():
        service.pop("ports", None)
        build = service.get("build")
        refused = [f"`{option}`" for option in service.keys() - ALLOWED]
        if build and (build.keys() - {"context", "dockerfile", "args"} or build["dockerfile"] != "Dockerfile"
                      or not Path(build["context"]).resolve().is_relative_to(Path(repo).resolve())):
            refused.append("a `build` with more than a folder of the repository and `args`")
        if any(volume["type"] != "volume" for volume in service.get("volumes") or []):
            refused.append("a folder of the machine under `volumes`")
        if set(service.get("security_opt") or []) - {"no-new-privileges", "no-new-privileges:true"}:
            refused.append("a `security_opt` other than `no-new-privileges`")
        if refused:
            raise AppFailed(f"the service {name} uses {', '.join(sorted(refused))}. If that's safe, allow it in pipeline/running_app.py first.")
    for name, secret in app.get("secrets", {}).items():
        if secret.get("file") != str(key):
            raise AppFailed(f"the secret {name} isn't the file that KEY_FILE names")
    return {
        "services": app["services"],
        "networks": {name: CUT_OFF for name in app.get("networks", {})},
        "volumes": {name: {} for name in app.get("volumes", {})},
        "secrets": {name: {"file": str(key)} for name in app.get("secrets", {})},
    }


def get_image(name, service):
    build = service.pop("build", None)
    if not build:
        done = docker("pull", "--quiet", service["image"])
        if done.returncode:
            raise RuntimeError(f"the image of {name} can't be downloaded: {done.stderr[-1000:]}")
        return
    service["image"] = f"{PROJECT}-{name}"
    # An optimized build would take minutes longer.
    args = {**build.get("args", {}), "PROFILE": "dev"}
    command = ["build", "--quiet", "--tag", service["image"], *(f"--build-arg={arg}={value}" for arg, value in args.items() if value is not None)]
    if "HTTPS_PROXY" in os.environ:  # A build on a machine behind a proxy, such as a cloud thread's.
        command += ["--network", "host", "--build-arg", "HTTPS_PROXY"]
        if certificates := os.environ.get("NODE_EXTRA_CA_CERTS"):
            command.append(f"--secret=id=ca,src={certificates}")
    done = docker(*command, build["context"])
    if done.returncode:
        raise AppFailed(f"the image of {name} doesn't build:\n{done.stderr[-3000:]}")


def try_script(browser, script, *options):
    """Run a script in a browser that is signed in to the app. browser_check.js says what its exit code means."""
    return subprocess.run(
        ["docker", "run", "--interactive", "--rm", "--network", NETWORK, "--env", f"ADDRESS={ADDRESS}", "--env", f"PASSWORD={PASSWORD}", *options,
         "--volume", f"{HERE}/browser_check.js:/app/check.js:ro", "--entrypoint", "node", browser, "/app/check.js"],
        input=script, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120,
    )


@contextmanager
def running(repo, config):
    """The app at ADDRESS, seen only from NETWORK, with PASSWORD set and nothing in it.

    Gives the made-up word that CHECK_PAGE shows, which proves that a browser on that network works.
    """
    repo, word = Path(repo).resolve(), secrets.token_hex(8)
    with tempfile.TemporaryDirectory() as folder:
        # Made up for this run, so there is nothing real to leak.
        key, file = Path(folder, "key"), Path(folder, "compose.json")
        key.write_bytes(secrets.token_bytes(32))
        app = contain(read(repo, config["app"], key), repo, key)
        with ThreadPoolExecutor() as pool:
            list(pool.map(get_image, *zip(*app["services"].items())))
        serve = f"require('http').createServer((_, answer) => answer.end('{word}')).listen({CHECK_PAGE.split(':')[-1].strip('/')})"
        app["services"]["the-check"] = {"image": config["browser"], "entrypoint": ["node", "-e", serve], "network_mode": "service:dashboard"}
        file.write_text(json.dumps(app))

        def compose(*arguments):
            return docker("compose", "--project-name", PROJECT, "--file", str(file), *arguments)

        try:
            started = compose("up", "--detach", "--no-build", "--wait", "--wait-timeout", "180")
            if started.returncode:
                raise AppFailed(f"{started.stderr[-1000:]}\n{compose('logs', '--no-color', '--tail', '20').stdout[-2000:]}")
            codes = re.findall(r"The one-time code for the dashboard is (\w+)", compose("logs", "--no-log-prefix", "backend").stdout)
            if not codes:
                raise AppFailed("the backend's log has no one-time code for the dashboard")
            # A reviewer who can't get in would find nothing.
            opened = try_script(config["browser"], "", "--env", f"CODE={codes[-1]}")
            if opened.returncode == 2:
                raise AppFailed(opened.stdout[-3000:])
            if opened.returncode:
                raise RuntimeError(f"the browser doesn't work: {opened.stdout[-1000:]}")
            yield word
        finally:
            compose("down", "--volumes", "--remove-orphans", "--timeout", "0")
