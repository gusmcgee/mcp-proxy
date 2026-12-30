#!/usr/bin/env -S uv run --script
import json
import os
import subprocess
import sys
from pathlib import Path
from urllib.parse import quote

import decide
import github
import rules

ROOT = Path(__file__).resolve().parents[2]
FITS_IN_ONE_LINUX_SETTING = 100_000


def find(get, repository, branch):
    owner = repository.split("/")[0]
    pulls = get(f"repos/{repository}/pulls?state=open&head={quote(f'{owner}:{branch}', safe='')}")
    return pulls[0] if len(pulls) == 1 else None


def read_issues(get, repository, said, base, head):
    messages = rules.git(ROOT, "log", "--format=%B", f"{base}..{head}")
    issues = {}
    for number in rules.mentions(f"{said}\n{messages}"):
        issue = get(f"repos/{repository}/issues/{number}")
        is_open = issue and issue["state"] == "open" and "pull_request" not in issue
        issues[number] = (issue["body"] or "") if is_open else None
    return issues


def checkpoint(repo, base, default, head):
    merged = subprocess.run(["git", "-C", repo, "merge-base", "--is-ancestor", head, "refs/pipeline/default"]).returncode == 0
    blocked = [] if merged else [f"`{base}` only takes what is already in `{default}`. Change the target of this pull request to `{default}`."]
    return {"blocked": blocked, "ask": [], "tests": [], "reviewers": []}


def last_findings(comments):
    found = [comment["body"] for comment in comments if comment["user"]["login"] == decide.BOT and comment["body"].startswith("**Blocked**")]
    return found[-1][:20000] if found else ""


def take_back():
    repository = os.environ["REPOSITORY"]
    if pull := find(github.get, repository, os.environ["BRANCH"]):
        decide.set_status(repository, pull["head"]["sha"], pull["base"]["ref"], "running", os.environ["RUN"])


def main():
    repository, branch, default, run = (os.environ[name] for name in ("REPOSITORY", "BRANCH", "DEFAULT", "RUN"))
    pull = find(github.get, repository, branch)
    head = pull and pull["head"]["sha"]
    tests = pull and github.newest_tests(repository, head)
    if not tests or tests["status"] != "completed" or tests["conclusion"] == "cancelled":
        print(f"Nothing to judge: {branch} doesn't have exactly one open pull request whose tests have run.")
        return

    number, base = pull["number"], pull["base"]["ref"]
    # GitHub sends no `requested` event when someone starts tests again.
    decide.set_status(repository, head, base, "running", run)
    for name, value in {"pull": number, "commit": head, "base": base}.items():
        github.output(name, value)

    config = json.loads((ROOT / ".github/pipeline/config.json").read_text())
    # GitHub's own `base.sha` of a pull request is as old as its last push.
    rules.git(ROOT, "fetch", "--no-tags", "origin", head, f"+refs/heads/{base}:refs/pipeline/base", f"+refs/heads/{default}:refs/pipeline/default")
    start = rules.merge_base(ROOT, "refs/pipeline/base", head)
    said, unbuilt = f"{pull['title']}\n\n{pull['body'] or ''}", []
    if tests["conclusion"] != "success":
        verdict = {"blocked": [f"The tests failed. [This run]({tests['html_url']}) says which check and why."], "ask": [], "tests": [], "reviewers": []}
    elif base != default:
        verdict = checkpoint(ROOT, base, default, head)
    else:
        issues = read_issues(github.get, repository, said, "refs/pipeline/base", head)
        change = rules.load(ROOT, "refs/pipeline/base", head, config, said, issues)
        unbuilt, verdict = change.new_list, rules.judge(change, config)
    if verdict["blocked"]:
        verdict["reviewers"] = []
    verdict["tests"] = verdict["tests"][:100]
    gate = {
        "start": start, "commit": head, "description": said[:20000], "verdict": verdict, "unbuilt": unbuilt,
        "earlier": last_findings(github.pages(f"repos/{repository}/issues/{number}/comments")),
    }
    if len(json.dumps(gate)) > FITS_IN_ONE_LINUX_SETTING:
        gate["description"] = gate["earlier"] = "Too long to show."
    print(json.dumps(gate, indent=2))
    github.output("reviewers", verdict["reviewers"])
    github.output("gate", gate)


if __name__ == "__main__":
    take_back() if sys.argv[1:] == ["take-back"] else main()
