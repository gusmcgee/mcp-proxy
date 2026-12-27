#!/usr/bin/env python3
"""Find the pull request to judge, apply the rules, and write gate.json for the next jobs.

Reads BRANCH and REPOSITORY. Everything else comes from GitHub's own records.
"""
import json
import os
import sys
from pathlib import Path
from urllib.parse import quote

import github
import rules
from decide import read_records

ROOT = Path(__file__).resolve().parent.parent
CI = ".github/workflows/ci.yml"


class Stop(Exception):
    """There is nothing to judge right now."""


def find(get, repository, branch):
    owner = repository.split("/")[0]
    # Only branches of this repository. A copy's branch is never looked up.
    pulls = get(f"repos/{repository}/pulls?state=open&head={quote(f'{owner}:{branch}', safe='')}")
    if not pulls:
        raise Stop(f"no open pull request from {branch}")
    if len(pulls) > 1:
        raise Stop(f"more than one open pull request from {branch}")
    pull = pulls[0]
    runs = [
        run for run in get(f"repos/{repository}/actions/runs?head_sha={pull['head']['sha']}&per_page=100")["workflow_runs"]
        if run["path"] == CI
        and run["event"] in ("pull_request", "workflow_dispatch")
        and (run["head_repository"] or {}).get("full_name") == repository
    ]
    newest = max(runs, key=lambda run: run["created_at"], default=None)
    if not newest or newest["status"] != "completed" or newest["conclusion"] != "success":
        raise Stop("its tests haven't passed on the newest commit")
    return pull


def read_issues(get, repository, numbers):
    issues = {}
    for number in numbers:
        issue = get(f"repos/{repository}/issues/{number}")
        is_open = issue and issue["state"] == "open" and "pull_request" not in issue
        issues[number] = (issue["body"] or "") if is_open else None
    return issues


def main():
    repository, branch = os.environ["REPOSITORY"], os.environ["BRANCH"]
    try:
        pull = find(github.get, repository, branch)
    except Stop as reason:
        print(f"Nothing to judge: {reason}.")
        github.output("go", "no")
        return

    number, head, base = pull["number"], pull["head"]["sha"], pull["base"]["sha"]
    github.output("pull", number)
    github.output("commit", head)
    rules.git(ROOT, "fetch", "--no-tags", "origin", head, base)
    config = json.loads((ROOT / "pipeline/config.json").read_text())
    issues = read_issues(github.get, repository, rules.mentions(pull["body"]))
    verdict = rules.judge(rules.load(ROOT, base, head, config, pull["body"], issues), config)
    gate = {
        "pull": number,
        "branch": branch,
        "commit": head,
        "patch": rules.patch_id(ROOT, base, head),
        "verdict": verdict,
        "history": read_records(github.pages(f"repos/{repository}/issues/{number}/comments")),
    }
    Path("gate.json").write_text(json.dumps(gate, indent=2))
    print(json.dumps(gate, indent=2))
    github.output("reviewers", verdict["reviewers"])
    github.output("go", "yes")


if __name__ == "__main__":
    sys.exit(main())
