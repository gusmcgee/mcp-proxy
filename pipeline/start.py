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


def newest_run(get, repository, commit):
    """GitHub's record of the newest test run on this commit, or None. Never anything the run wrote."""
    runs = [
        run for run in get(f"repos/{repository}/actions/runs?head_sha={commit}&per_page=100")["workflow_runs"]
        if run["path"] == CI
        and run["event"] in ("pull_request", "workflow_dispatch")
        and (run["head_repository"] or {}).get("full_name") == repository
        # GitHub keeps the run of a workflow's own push until someone allows it. It never ran.
        and run["conclusion"] != "action_required"
    ]
    # Two can start in the same second. The time comes first, because a run that is started again keeps its number.
    return max(runs, key=lambda run: (run["run_started_at"], run["run_number"]), default=None)


def check_tests(get, repository, commit):
    newest = newest_run(get, repository, commit)
    if not newest or newest["status"] != "completed" or newest["conclusion"] != "success":
        raise Stop("its tests haven't passed on the newest commit")


def read_issues(get, repository, body, base, head):
    """The issues that the description names, and those that only a commit does, because merging closes them too."""
    messages = rules.git(ROOT, "log", "--format=%B", f"{base}..{head}")
    issues = {}
    for number in rules.mentions(f"{body or ''}\n{messages}"):
        issue = get(f"repos/{repository}/issues/{number}")
        is_open = issue and issue["state"] == "open" and "pull_request" not in issue
        issues[number] = (issue["body"] or "") if is_open else None
    return issues


def carry_over(history, patch, base):
    """What earlier decisions on this pull request still mean for this version."""
    # The record of a broken first step or of a conflict knows nothing about the change.
    history = [record for record in history if "open" in record]
    same = [record for record in history if patch and record["patch"] == patch and record["base"] == base]
    passed = [record for record in same if record["state"] == "pass"]
    still_open = history[-1]["open"] if history else []
    return {
        # The same change on a newer main needs its tests again, but no new review, and no new question about what Gus approved.
        "reviewed": not still_open and any(record["state"] in ("pass", "ask") for record in same),
        "approved": passed[-1]["approved"] if passed else [],
        "open": still_open,
    }


def find_patch(repo, history, target, base, head):
    """What identifies this change. A version judged for `target` and then only brought up to date is still the same change."""
    for record in reversed(history):
        if "patch" in record and record["base"] == target and rules.only_updated(repo, record["commit"], head, base):
            return record["patch"]
    return rules.patch_id(repo, base, head)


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
    issues = read_issues(github.get, repository, pull["body"], base, head)
    change = rules.load(ROOT, base, head, config, pull["body"], issues)
    verdict = rules.judge(change, config)
    history = read_records(github.pages(f"repos/{repository}/issues/{number}/comments"))
    patch = find_patch(ROOT, history, pull["base"]["ref"], base, head)
    gate = {
        "commit": head,
        "base": pull["base"]["ref"],
        "start": rules.merge_base(ROOT, base, head),
        "patch": patch,
        "description": pull["body"],
        "verdict": verdict,
        "history": history,
        "unbuilt": change.new_list,
        **carry_over(history, patch, pull["base"]["ref"]),
    }
    if gate["reviewed"] or verdict["blocked"]:
        verdict["reviewers"] = []
    Path("gate.json").write_text(json.dumps(gate, indent=2))
    print(json.dumps(gate, indent=2))
    github.output("start", gate["start"])
    github.output("reviewers", verdict["reviewers"])
    github.output("go", "yes")


if __name__ == "__main__":
    sys.exit(main())
