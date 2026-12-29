"""The few GitHub calls the pipeline makes, with the token the workflow hands it."""
import json
import os
import time
import urllib.error
import urllib.request


def call(method, path, data=None, repeat=False):
    """`repeat` says that doing it twice does no harm, so a hiccup is tried again. Reading never does."""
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
            if wait is None or refused or not (repeat or method == "GET"):
                raise
            time.sleep(wait)


def get(path):
    """Return what's there, or None if it doesn't exist."""
    try:
        return call("GET", path)
    except urllib.error.HTTPError as error:
        if error.code in (404, 410):
            return None
        raise


def pages(path):
    """Return every entry of a list."""
    found, page = [], 1
    while True:
        entries = call("GET", f"{path}{'&' if '?' in path else '?'}per_page=100&page={page}")
        found += entries
        if len(entries) < 100:
            return found
        page += 1


def comment(repository, number, text):
    """Say something on a pull request that strangers can't comment on.

    The lock keeps strangers from talking to the agents that watch it. GitHub refuses a workflow's own comment too
    while it is on, so it comes off for a moment.
    """
    issue = f"repos/{repository}/issues/{number}"
    call("DELETE", f"{issue}/lock", repeat=True)
    try:
        call("POST", f"{issue}/comments", {"body": text})
    finally:
        call("PUT", f"{issue}/lock", {}, repeat=True)


def newest_tests(repository, commit):
    """GitHub's record of the newest test run on a commit, or None. Never anything the run wrote."""
    runs = [
        run for run in get(f"repos/{repository}/actions/runs?head_sha={commit}&per_page=100")["workflow_runs"]
        if run["path"] == ".github/workflows/ci.yml"
        and run["event"] in ("pull_request", "workflow_dispatch")
        and (run["head_repository"] or {}).get("full_name") == repository
        # GitHub keeps the run of a workflow's own push until someone allows it. It never ran.
        and run["conclusion"] != "action_required"
    ]
    # One that someone started by hand tests the branch alone, so it counts only where GitHub started none itself.
    # Two can start in the same second. The time comes before the number, which a run keeps when it's started again.
    return max(runs, key=lambda run: (run["event"] == "pull_request", run["run_started_at"], run["run_number"]), default=None)


def output(name, value):
    """Hand a value to the workflow's later jobs."""
    text = value if isinstance(value, str) else json.dumps(value)
    if "\n" in text:
        raise ValueError(f"{name} has a line break")
    with open(os.environ["GITHUB_OUTPUT"], "a") as file:
        file.write(f"{name}={text}\n")
