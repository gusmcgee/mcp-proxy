import json
import os
import re
import secrets
import subprocess
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
QUICK_BUILD = {"PROFILE": "dev"}
COMPOSE_IMAGE = "docker:29-cli@sha256:cc8dfc3346c62e18fef4a763004e6a4a09edbe23c2796b5a531bc416fea27439"
PROJECT = "pipeline"
DASHBOARD_NETWORK = f"container:{PROJECT}-dashboard-1"
ADDRESS = "http://localhost:8080/"
CHECK_PAGE = "http://localhost:8099/"
MADE_UP_PASSWORD = "made-up password"
TEST_SERVERS = ("http://open-server:8000/mcp", "http://test-server:8000/mcp")
OPTIONS_A_SERVICE_MAY_SET = {
    "build",
    "cap_drop",
    "command",
    "depends_on",
    "entrypoint",
    "environment",
    "healthcheck",
    "image",
    "init",
    "network_mode",
    "networks",
    "read_only",
    "restart",
    "security_opt",
    "tmpfs",
    "volumes",
}
# Docker gives the machine an address on every network, internal ones too, unless its gateway is isolated.
CUT_OFF = {"internal": True, "driver_opts": {"com.docker.network.bridge.gateway_mode_ipv4": "isolated"}}


class AppFailed(Exception):
    pass


def docker(*args):
    without_the_reviewers_token = {
        name: os.environ[name] for name in ("PATH", "HOME", "DOCKER_HOST") if name in os.environ
    }
    return subprocess.run(
        ["docker", *args],
        capture_output=True,
        text=True,
        errors="replace",
        env=without_the_reviewers_token,
        check=False,
    )


def read_where_only_the_change_is(repo, files):
    settings = {"DASHBOARD_PORT": "8080"}
    done = docker(
        "run",
        "--rm",
        "--network",
        "none",
        "--volume",
        f"{repo}:{repo}:ro",
        "--workdir",
        str(repo),
        *(f"--env={name}={value}" for name, value in settings.items()),
        "--entrypoint",
        "docker",
        COMPOSE_IMAGE,
        "compose",
        *(f"--file={file}" for file in files),
        "--project-directory",
        ".",
        "config",
        "--format",
        "json",
    )
    if done.returncode == 125:
        raise RuntimeError(f"Compose doesn't run: {done.stderr[-1000:]}")
    if done.returncode:
        raise AppFailed(f"Compose can't read {' and '.join(files)}:\n{done.stderr[-3000:]}")
    return json.loads(done.stdout)


def contain(app, repo):
    for name, service in app["services"].items():
        service.pop("ports", None)
        service.pop("pull_policy", None)
        build = service.get("build")
        refused = [f"`{option}`" for option in service.keys() - OPTIONS_A_SERVICE_MAY_SET]
        if build and (
            build.keys() - {"context", "dockerfile", "args"}
            or build["dockerfile"] != "Dockerfile"
            or not Path(build["context"]).resolve().is_relative_to(Path(repo).resolve())
        ):
            refused.append("a `build` with more than a folder of the repository and `args`")
        if "network_mode" in service and service["network_mode"] not in {
            f"service:{other}" for other in app["services"]
        }:
            refused.append("a `network_mode` other than another service's")
        if any(volume["type"] != "volume" for volume in service.get("volumes") or []):
            refused.append("a folder of the machine under `volumes`")
        if set(service.get("security_opt") or []) - {"no-new-privileges", "no-new-privileges:true"}:
            refused.append("a `security_opt` other than `no-new-privileges`")
        if refused:
            raise AppFailed(
                f"the service {name} uses {', '.join(sorted(refused))}. If that's safe, allow it in .github/pipeline/running_app.py first."
            )
    return {
        "services": app["services"],
        "networks": {name: CUT_OFF for name in app.get("networks", {})},
        "volumes": {name: {} for name in app.get("volumes", {})},
    }


def get_image(name, service):
    build = service.pop("build", None)
    if not build:
        done = docker("pull", "--quiet", service["image"])
        if done.returncode:
            raise RuntimeError(f"the image of {name} can't be downloaded: {done.stderr[-1000:]}")
        return
    service["image"] = f"{PROJECT}-{name}"
    args = {**build.get("args", {}), **QUICK_BUILD}
    command = [
        "build",
        "--quiet",
        f"--output=type=image,name={service['image']},compression=uncompressed",
        *(f"--build-arg={arg}={value}" for arg, value in args.items() if value is not None),
    ]
    if certificates := os.environ.get("NODE_EXTRA_CA_CERTS"):
        command.append(f"--secret=id=ca,src={certificates}")
    done = docker(*command, build["context"])
    if done.returncode:
        raise AppFailed(f"the image of {name} doesn't build:\n{done.stderr[-3000:]}")


def compose(*arguments):
    return docker("compose", "--project-name", PROJECT, *arguments)


def start(repo, config):
    repo, word, file = Path(repo).resolve(), secrets.token_hex(8), Path(tempfile.mkdtemp(), "compose.json")
    app = contain(read_where_only_the_change_is(repo, config["app"]), repo)
    with ThreadPoolExecutor() as pool:
        list(pool.map(get_image, *zip(*app["services"].items())))
    serve = f"require('http').createServer((_, answer) => answer.end('{word}')).listen({CHECK_PAGE.split(':')[-1].strip('/')})"
    app["services"]["the-check"] = {
        "image": config["browser"],
        "entrypoint": ["node", "-e", serve],
        "network_mode": "service:dashboard",
    }
    file.write_text(json.dumps(app))
    started = compose("--file", str(file), "up", "--detach", "--no-build", "--wait", "--wait-timeout", "180")
    if started.returncode:
        raise AppFailed(f"{started.stderr[-1000:]}\n{compose('logs', '--no-color', '--tail', '20').stdout[-2000:]}")
    codes = re.findall(
        r"The one-time code for the dashboard is (\w+)", compose("logs", "--no-log-prefix", "backend").stdout
    )
    if not codes:
        raise AppFailed("the backend's log has no one-time code for the dashboard")
    opened = subprocess.run(
        [
            "docker",
            "run",
            "--rm",
            "--network",
            DASHBOARD_NETWORK,
            "--env",
            f"ADDRESS={ADDRESS}",
            "--env",
            f"PASSWORD={MADE_UP_PASSWORD}",
            "--env",
            f"CODE={codes[-1]}",
            "--volume",
            f"{HERE}/sign_in.js:/app/sign_in.js:ro",
            "--entrypoint",
            "node",
            config["browser"],
            "/app/sign_in.js",
        ],
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        timeout=120,
        check=False,
    )
    if opened.returncode == 2:
        raise AppFailed(opened.stdout[-3000:])
    if opened.returncode:
        raise RuntimeError(f"the browser doesn't work: {opened.stdout[-1000:]}")
    return word


def stop():
    compose("down", "--volumes", "--remove-orphans", "--timeout", "0")
