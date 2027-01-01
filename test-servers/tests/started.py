import json
import os
import re
import subprocess
from pathlib import Path
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parent.parent.parent
PASSWORD = "made-up password"
CERTIFICATE = os.environ.get("NODE_EXTRA_CA_CERTS")


def run(*command, folder=ROOT, typed="", **environment):
    done = subprocess.run(
        command,
        cwd=folder,
        env={**os.environ, **environment},
        input=typed,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        check=False,
    )
    return done.returncode, done.stdout


def docker(*arguments):
    code, output = run("docker", *arguments)
    if code:
        raise AssertionError(f"docker {' '.join(map(str, arguments))}: {output}")
    return output


def how_tests_build(services):
    build = {"args": {"PROFILE": "dev"}, **({"secrets": ["ca"]} if CERTIFICATE else {})}
    return json.dumps(
        {
            "services": {service: {"build": build} for service in services},
            **({"secrets": {"ca": {"file": CERTIFICATE}}} if CERTIFICATE else {}),
        }
    )


ASK_THROUGH_THE_SOCKET = """
    my $server = IO::Socket::UNIX->new("/run/localhost/socket") or die "no socket: $!";
    print $server "GET / HTTP/1.1\\r\\nHost: $ARGV[0]\\r\\nConnection: close\\r\\n\\r\\n";
    print <$server>;
"""


class Copy:
    def __init__(self, project, file, dashboard, builds, **environment):
        self.project, self.file, self.environment = project, file, environment
        self.override = how_tests_build(builds)
        self.dashboard = f"http://localhost:{dashboard}"
        self.label = f"label=com.docker.compose.project={project}"

    def compose(self, *arguments, folder=ROOT):
        files = ["--file", self.file, "--file", "-"]
        return run(
            "docker",
            "compose",
            "--project-name",
            self.project,
            *files,
            *arguments,
            folder=folder,
            typed=self.override,
            **self.environment,
        )

    def works(self, *arguments, **options):
        code, output = self.compose(*arguments, **options)
        if code:
            raise AssertionError(
                f"{' '.join(arguments)} ended with {code}: {output}\n{self.compose('logs')[1][-5000:]}"
            )
        return output

    def container(self, service):
        return docker(
            "ps", "--all", "--quiet", "--filter", self.label, "--filter", f"label=com.docker.compose.service={service}"
        ).strip()

    def containers(self):
        return docker("ps", "--all", "--quiet", "--filter", self.label).split()

    def volumes(self):
        return docker("volume", "ls", "--quiet", "--filter", self.label).split()

    def published(self):
        return [
            (binding["HostIp"], binding["HostPort"], inner.removesuffix("/tcp"))
            for container in json.loads(docker("inspect", *self.containers()))
            for inner, bindings in container["NetworkSettings"]["Ports"].items()
            for binding in bindings or []
        ]

    def api(self, path, body=None, secret=""):
        headers = {"Content-Type": "application/json", "Authorization": f"Bearer {secret}", "Origin": self.dashboard}
        with urlopen(
            Request(f"{self.dashboard}/api/{path}", None if body is None else json.dumps(body).encode(), headers),
            timeout=30,
        ) as answer:
            return json.loads(answer.read() or "null")

    def asks_localhost(self, host):
        ask = ["perl", "-MIO::Socket::UNIX", "-e", ASK_THROUGH_THE_SOCKET, host]
        return self.works("exec", "--no-TTY", "backend", *ask)

    def page(self):
        with urlopen(self.dashboard, timeout=30) as answer:
            return answer.read().decode()

    def set_password(self, printed):
        code = re.findall(r"one-time code for the dashboard is (\w{20})\b", printed)[-1]
        return self.api("password", {"code": code, "password": PASSWORD})["secret"]
