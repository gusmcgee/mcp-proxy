#!/usr/bin/env python3
"""Keep pull requests moving when nobody pushes to them. Runs every hour and whenever main changes.

Reads REPOSITORY. A passed change is updated when its target moved, and a judgment that waited or crashed is
tried again. It also deletes the branches of finished drills, because threads can't.
"""
import os
import sys
import time
from urllib.error import HTTPError
from urllib.parse import quote

import decide
import github
import start

REVIEW = "actions/workflows/review.yml"
LOOKS = 20


def next_step(head, records, tests, behind, running):
    """What to start for the version `head`: "tests", "review", "update" or None. "running" means it's under way."""
    if running:
        return "running"
    if tests is None:
        return "tests"
    if tests != "success":
        return None
    states = [record["state"] for record in records if record["commit"] == head]
    if not states or states[-1] == "waiting":
        return "review"
    if states[-1] == "broken":
        return "review" if states.count("broken") < decide.TRIES else None
    return "update" if states[-1] == "pass" and behind else None


def update(api, repository, pull):
    """Merge the target into the branch and start the tests, because a workflow's own push starts none.

    Returns whether it did.
    """
    number, head = pull["number"], pull["head"]["sha"]
    try:
        api.call("PUT", f"repos/{repository}/pulls/{number}/update-branch", {"expected_head_sha": head})
    except HTTPError as error:
        if error.code not in (403, 422):
            raise
        if api.get(f"repos/{repository}/pulls/{number}")["head"]["sha"] != head:
            return False  # Someone pushed just now, and that push started its own tests.
        base = pull["base"]["ref"]
        # On record, so it's said once, and an agent gets sent if nobody reacts.
        record = decide.write_record({"state": "conflict", "commit": head})
        text = f"**Passed, but behind `{base}`.** GitHub can't update it, most likely because of a conflict. Merge `{base}` into this branch and push.\n\n{record}"
        github.comment(repository, number, text)
        return False
    # GitHub updates it a moment later, and the tests have to run on the new version.
    for _ in range(20):
        if api.get(f"repos/{repository}/pulls/{number}")["head"]["sha"] != head:
            break
        time.sleep(3)
    api.call("POST", f"repos/{repository}/actions/workflows/ci.yml/dispatches", {"ref": pull["head"]["ref"]})
    return True


def follow(move, numbers, pause=lambda: time.sleep(45)):
    """Start the review of what this run sent to its tests. GitHub starts none after tests that a workflow started."""
    for _ in range(LOOKS):
        if not numbers:
            return
        pause()
        numbers = [number for number in numbers if move(number) in ("running", "tests")]


def finished_drills(branches, pulls):
    """`pulls` lists every (branch, state) there ever was."""
    closed = {branch for branch, state in pulls if state == "closed"}
    still_open = {branch for branch, state in pulls if state == "open"}
    return [branch for branch in branches if branch.startswith("drill/") and branch in closed - still_open]


def look(repository, pull):
    """Return the next step for one pull request."""
    branch, head = pull["head"]["ref"], pull["head"]["sha"]
    comments = github.pages(f"repos/{repository}/issues/{pull['number']}/comments")
    tests = start.newest_run(github.get, repository, head)
    reviews = github.get(f"repos/{repository}/{REVIEW}/runs?per_page=50")["workflow_runs"]
    running = bool(tests) and tests["status"] != "completed" or any(
        run["status"] != "completed" and run["display_title"] == f"Review {branch}" for run in reviews
    )
    compared = github.get(f"repos/{repository}/compare/{quote(pull['base']['ref'], safe='')}...{head}")
    return next_step(head, decide.read_records(comments), tests and tests["conclusion"], compared["behind_by"] > 0, running)


def main():
    repository, failed = os.environ["REPOSITORY"], False

    def move(number):
        """Do the next step for one pull request, and return it."""
        nonlocal failed
        try:
            pull = github.get(f"repos/{repository}/pulls/{number}")
            branch, step = pull["head"]["ref"], pull["state"] == "open" and look(repository, pull)
            print(f"#{number}: {step or 'nothing to do'}", flush=True)
            if step == "tests":
                github.call("POST", f"repos/{repository}/actions/workflows/ci.yml/dispatches", {"ref": branch})
            elif step == "review":
                github.call("POST", f"repos/{repository}/{REVIEW}/dispatches", {"ref": "main", "inputs": {"branch": branch}})
            elif step == "update":
                return "tests" if update(github, repository, pull) else None
            return step
        except (HTTPError, OSError) as error:
            # One odd pull request must not hold up the others.
            print(f"::error::#{number}: {error}")
            failed = True

    pulls = github.pages(f"repos/{repository}/pulls?state=all")
    ours = [pull for pull in pulls if (pull["head"]["repo"] or {}).get("full_name") == repository]
    sent = [pull["number"] for pull in ours if pull["state"] == "open" and move(pull["number"]) == "tests"]
    branches = [branch["name"] for branch in github.pages(f"repos/{repository}/branches")]
    for branch in finished_drills(branches, [(pull["head"]["ref"], pull["state"]) for pull in ours]):
        print(f"Deleting {branch}")
        github.call("DELETE", f"repos/{repository}/git/refs/heads/{quote(branch)}")
    follow(move, sent)
    return failed


if __name__ == "__main__":
    sys.exit(main())
