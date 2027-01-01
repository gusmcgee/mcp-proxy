import json
import os
import time
import urllib.error
import urllib.request
from pathlib import Path

HANDED_ON = Path("handed-on")


def call(method, path, data=None, safe_to_repeat=False):
    request = urllib.request.Request(
        f"{os.environ.get('GITHUB_API_URL', 'https://api.github.com')}/{path}",
        method=method,
        data=None if data is None else json.dumps(data).encode(),
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {os.environ['GH_TOKEN']}",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    )
    for wait in (2, 10, None):
        try:
            with urllib.request.urlopen(request, timeout=30) as response:
                return json.loads(response.read() or "null")
        except OSError as error:
            refused = isinstance(error, urllib.error.HTTPError) and error.code < 500
            if wait is None or refused or not (safe_to_repeat or method == "GET"):
                raise
            time.sleep(wait)


def get(path):
    try:
        return call("GET", path)
    except urllib.error.HTTPError as error:
        if error.code in (404, 410):
            return None
        raise


def pages(path):
    found, page = [], 1
    while True:
        entries = call("GET", f"{path}{'&' if '?' in path else '?'}per_page=100&page={page}")
        found += entries
        if len(entries) < 100:
            return found
        page += 1


def comment(repository, number, text):
    call("POST", f"repos/{repository}/issues/{number}/comments", {"body": text})


def hand_on(name, value):
    HANDED_ON.mkdir(exist_ok=True)
    (HANDED_ON / f"{name}.json").write_text(json.dumps(value))


def handed_on(name):
    return json.loads((HANDED_ON / f"{name}.json").read_text())


def output(name, value):
    text = value if isinstance(value, str) else json.dumps(value)
    if "\n" in text:
        raise ValueError(f"{name} has a line break")
    with open(os.environ["GITHUB_OUTPUT"], "a") as file:
        file.write(f"{name}={text}\n")
