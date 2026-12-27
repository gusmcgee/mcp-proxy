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
    return pulls[0]


def check_tests(get, repository, commit):
    """Trust only GitHub's record of the test run, never anything the run wrote."""
    runs = [
        run for run in get(f"repos/{repository}/actions/runs?head_sha={commit}&per_page=100")["workflow_runs"]
        if run["path"] == CI
        and run["event"] in ("pull_request", "workflow_dispatch")
        and (run["head_repository"] or {}).get("full_name") == repository
    ]
    newest = max(runs, key=lambda run: run["run_started_at"], default=None)
    if not newest or newest["status"] != "completed" or newest["conclusion"] != "success":
        raise Stop("its tests haven't passed on the newest commit")


def read_issues(get, repository, numbers):
    issues = {}
    for number in numbers:
        issue = get(f"repos/{repository}/issues/{number}")
        is_open = issue and issue["state"] == "open" and "pull_request" not in issue
        issues[number] = (issue["body"] or "") if is_open else None
    return issues


def carry_over(history, patch, base):
    """What earlier decisions on this pull request still mean for this version."""
    same = [record for record in history if patch and record["patch"] == patch and record["base"] == base]
    passed = [record for record in same if record["state"] == "pass"]
    return {
        # The same change on a newer main needs its tests again, but no new review and no new question.
        "reviewed": any(record["state"] in ("pass", "ask") for record in same),
        "approved": passed[-1]["approved"] if passed else [],
        "open": history[-1]["open"] if history else [],
    }


def missing_tests(found, names):
    return [
        f"Add the failing test `{finding['test']['name']}` from the last review, so the problem can't come back."
        for finding in found if finding["test"]["kind"] == "rust" and finding["test"]["name"] not in names
    ]


def main():
    repository, branch = os.environ["REPOSITORY"], os.environ["BRANCH"]
    try:
        pull = find(github.get, repository, branch)
        # Known from here on, so the last job can say so if something breaks.
        github.output("pull", pull["number"])
        github.output("commit", pull["head"]["sha"])
        check_tests(github.get, repository, pull["head"]["sha"])
    except Stop as reason:
        print(f"Nothing to judge: {reason}.")
        github.output("go", "no")
        return

    number, head = pull["number"], pull["head"]["sha"]
    # The pull request's own note of its base is as old as its last push.
    rules.git(ROOT, "fetch", "--no-tags", "origin", head, f"+refs/heads/{pull['base']['ref']}:refs/pipeline/base")
    base = rules.git(ROOT, "rev-parse", "refs/pipeline/base").strip()
    config = json.loads((ROOT / "pipeline/config.json").read_text())
    issues = read_issues(github.get, repository, rules.mentions(pull["body"]))
    change = rules.load(ROOT, base, head, config, pull["body"], issues)
    verdict = rules.judge(change, config)
    history = read_records(github.pages(f"repos/{repository}/issues/{number}/comments"))
    gate = {
        "pull": number,
        "branch": branch,
        "commit": head,
        "base": pull["base"]["ref"],
        "start": rules.merge_base(ROOT, base, head),
        "patch": rules.patch_id(ROOT, base, head),
        "verdict": verdict,
        "history": history,
        "unbuilt": change.new_list,
        **carry_over(history, rules.patch_id(ROOT, base, head), pull["base"]["ref"]),
    }
    verdict["blocked"] += missing_tests(gate["open"], rules.test_names(ROOT, head, config))
    if gate["reviewed"] or verdict["blocked"]:
        verdict["reviewers"] = []
    Path("gate.json").write_text(json.dumps(gate, indent=2))
    print(json.dumps(gate, indent=2))
    github.output("start", gate["start"])
    github.output("reviewers", verdict["reviewers"])
    github.output("go", "yes")


if __name__ == "__main__":
    sys.exit(main())
