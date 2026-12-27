"""Run a change's app in a container that can reach nothing but the browser next to it."""
import secrets
import subprocess
from contextlib import contextmanager
from pathlib import Path

NETWORK = "pipeline"


class AppFailed(Exception):
    """The change's app doesn't build or doesn't start."""


def docker(*args, **options):
    return subprocess.run(["docker", *args], capture_output=True, text=True, **options)


@contextmanager
def running(repo, config):
    """The app at http://the-app:8080, seen only from the network called NETWORK.

    Not "app": browsers insist on https for every name that ends in the .app domain.
    """
    image = "pipeline-app"
    built = docker("build", "-q", "-t", image, str(Path(repo, config["app"]["folder"])))
    if built.returncode:
        raise AppFailed(f"its image doesn't build:\n{built.stderr[-3000:]}")
    docker("network", "create", "--internal", NETWORK)
    # A key made up for this run, so there is nothing real to leak.
    started = docker("run", "-d", "--name", "the-app", "--network", NETWORK, "--memory", "1g", "--cap-drop", "ALL",
                     "-e", f"{config['app']['secret']}={secrets.token_hex(8)}", image)
    try:
        if started.returncode:
            raise RuntimeError(f"the app doesn't start: {started.stderr[-1000:]}")
        wait = "for (let i = 0; i < 60; i++) { try { await fetch('http://the-app:8080/'); process.exit(0) } catch { await new Promise(r => setTimeout(r, 500)) } } process.exit(1)"
        ready = docker("run", "--rm", "--network", NETWORK, "--entrypoint", "node", config["browser"], "--input-type=module", "-e", wait)
        if ready.returncode:
            if docker("image", "inspect", config["browser"]).returncode:
                raise RuntimeError(f"the browser's image is missing:\n{ready.stderr[-1000:]}")
            log = docker("logs", "the-app")
            raise AppFailed(f"it never answered:\n{(log.stdout + log.stderr)[-3000:]}")
        yield
    finally:
        docker("rm", "-f", "the-app")
        docker("network", "rm", NETWORK)
