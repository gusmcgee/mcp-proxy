#!/usr/bin/env python3
"""Keep pull requests moving when nobody pushes to them. No agent runs for this.

Usage: waiting.py [NUMBER]
With a number it looks at that pull request only. review.yml does that at its end. keep-moving looks at all of them.

Every open pull request waits for exactly one of these:
- GitHub: a passed change is updated when its target moved, and a judgment that waited or crashed is tried again.
- Its agent: it's told at once if the tests failed or there's a conflict, because GitHub doesn't always tell it. After an
  hour of silence a comment wakes it, and after hours more the next one tells Gus. That part is only the backup, and
  GitHub's timer runs it late.
- Gus: nothing to do. GitHub told Gus when it asked.
Gus is also told when an issue is ready and nothing has moved for hours.
Reads REPOSITORY and GITHUB_RUN_ID.
"""
import os
import sys
import time
from datetime import datetime, timedelta, timezone
from urllib.error import HTTPError
from urllib.parse import quote

import decide
import github
import issues
import start

REVIEW = "actions/workflows/review.yml"
REMIND_AFTER = timedelta(hours=1)
STANDSTILL = "<!-- standstill -->"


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


def read_pull(repository, number):
    """The pull request, once GitHub knows whether it has a conflict. It works that out only when someone asks."""
    for _ in range(6):
        pull = github.get(f"repos/{repository}/pulls/{number}")
        if pull["state"] != "open" or pull["mergeable"] is not None:
            break
        time.sleep(3)
    return pull


def conflict_mark(head):
    return f"<!-- conflict {head} -->"


def conflict(pull, comments):
    """What to say about a conflict, once for each version. None if there's nothing to say."""
    base, mark = pull["base"]["ref"], conflict_mark(pull["head"]["sha"])
    if pull["mergeable"] is not False or any(comment["user"]["login"] == decide.BOT and mark in (comment["body"] or "") for comment in comments):
        return None
    return f"**This has a conflict with `{base}`.** If you wrote this, merge `{base}` into this branch and push, even if it waits for Gus.\n\n{mark}"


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
        text = f"**Passed, but behind `{base}`.** GitHub can't update it, most likely because of a conflict. Merge `{base}` into this branch and push.\n\n{conflict_mark(head)}\n\n{record}"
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
    while numbers:  # The tests have a time limit of their own, and so has the job that runs this.
        pause()
        numbers = [number for number in numbers if move(number) in ("running", "tests")]


def failed_in_a_row(runs, repository):
    """How many versions in a row failed their tests, from the newest back. `runs` lists test runs, newest first."""
    failed = []
    for run in runs:
        if (run["head_repository"] or {}).get("full_name") != repository:
            continue
        if run["conclusion"] in (None, "cancelled", "action_required") or run["head_sha"] in failed:
            continue
        if run["conclusion"] == "success":
            break
        failed.append(run["head_sha"])
    return len(failed)


def reminder(head):
    return f"<!-- reminder {head} -->"


def remind(pull, comments, failed, run, gus, now):
    """What to say when it's the agent's turn and nothing happens, or its tests failed. None if there's nothing to say.

    `failed` is how many versions in a row did, and `run` links to this version's test run if it did.
    """
    mark = reminder(pull["head"]["sha"])
    said = sum(comment["user"]["login"] == decide.BOT and mark in (comment["body"] or "") for comment in comments)
    need = issues.stuck(pull, decide.read_records(comments), now, issues.ABANDONED_AFTER if said else REMIND_AFTER)
    if failed >= decide.ASK_GUS:
        if said:
            return None  # It's Gus's turn.
        text = f"**The tests failed on {failed} versions in a row.** @{gus}, this needs you.\n\n**If you wrote this, stop here. Ask Gus one plain question about what to do.**"
    elif failed >= decide.FRESH_AGENT and not said:
        text = f"**The tests failed on {failed} versions in a row. If you wrote the last ones, stop and ask the coordinator to start a fresh thread on this pull request.**"
    elif run and not said:
        text = f"**The tests failed.** If you wrote this, [this run]({run}) says which check and why. Fix it and push."
    elif need and not said:
        text = f"**Nothing has happened here for a while: {need}.** If you wrote this, go on with it now. The comment above says what's open. If you're still at it, push what you have or say so here. If you can't, ask the coordinator to start a fresh thread on it."
    elif need and said == 1:
        text = f"**@{gus}, this is stuck.** Its agent was reminded and nothing happened: {need}. Ask Claude in the project to start a fresh thread on it, or close it."
    else:
        return None
    return f"{text}\n\n{mark}"


def look(repository, pull):
    """Return the next step for one pull request, its comments, and a link to its test run if that failed."""
    branch, head = pull["head"]["ref"], pull["head"]["sha"]
    comments = github.pages(f"repos/{repository}/issues/{pull['number']}/comments")
    tests = start.newest_run(github.get, repository, head)
    reviews = github.get(f"repos/{repository}/{REVIEW}/runs?per_page=50")["workflow_runs"]
    running = bool(tests) and tests["status"] != "completed" or any(
        # "waiting" means that it's done and only Gus's button is left.
        run["status"] not in ("completed", "waiting") and run["display_title"] == f"Review {branch}"
        # The review that calls this at its end is done with it.
        and str(run["id"]) != os.environ["GITHUB_RUN_ID"]
        for run in reviews
    )
    compared = github.get(f"repos/{repository}/compare/{quote(pull['base']['ref'], safe='')}...{head}")
    step = next_step(head, decide.read_records(comments), tests and tests["conclusion"], compared["behind_by"] > 0, running)
    failed = tests and tests["conclusion"] not in (None, "success", "cancelled")
    return step, comments, tests["html_url"] if failed else None


def tell_standstill(repository, pulls):
    """Tell Gus on the first ready issue that nothing moves. An agent can work for hours before its pull request is there."""
    now = datetime.now(timezone.utc)
    working, found, _, ready = issues.overview(repository)
    moved = max(pull["updated_at"] for pull in pulls)
    if working or not ready or not issues.quiet(max([moved, *(issue["updated_at"] for issue in found)]), now):
        return
    number = ready[0]["number"]
    comments = github.pages(f"repos/{repository}/issues/{number}/comments")
    if not any(comment["user"]["login"] == decide.BOT and STANDSTILL in comment["body"] and comment["created_at"] > moved for comment in comments):
        gus = repository.split("/")[0]
        github.comment(repository, number, f"**@{gus}, this is ready, and nothing has moved for hours.** Ask Claude in the project to go on.\n\n{STANDSTILL}")


def main(*only):
    repository, failed = os.environ["REPOSITORY"], False

    def move(number):
        """Do the next step for one pull request, and return it."""
        nonlocal failed
        try:
            pull = read_pull(repository, number)
            if pull["state"] != "open":
                return None
            branch, (step, comments, run) = pull["head"]["ref"], look(repository, pull)
            if text := conflict(pull, comments):
                github.comment(repository, number, text)
            if step == "update" and pull["mergeable"] is False:
                step = None
            print(f"#{number}: {step or 'nothing to do'}", flush=True)
            if step == "tests":
                github.call("POST", f"repos/{repository}/actions/workflows/ci.yml/dispatches", {"ref": branch})
            elif step == "review":
                github.call("POST", f"repos/{repository}/{REVIEW}/dispatches", {"ref": "main", "inputs": {"branch": branch}})
            elif step == "update":
                return "tests" if update(github, repository, pull) else None
            elif not step:
                runs = github.get(f"repos/{repository}/actions/workflows/ci.yml/runs?branch={quote(branch, safe='')}&per_page=100")
                owner = repository.split("/")[0]
                text = remind(pull, comments, failed_in_a_row(runs["workflow_runs"], repository), run, owner, datetime.now(timezone.utc))
                if text:
                    github.comment(repository, number, text)
            return step
        except OSError as error:
            # One odd pull request must not hold up the others.
            print(f"::error::#{number}: {error}")
            failed = True
            return "running"  # Nobody knows, so whoever follows it looks again.

    if only:
        number = int(only[0])
        follow(move, [number] if move(number) == "tests" else [])
        return failed

    pulls = github.pages(f"repos/{repository}/pulls?state=all")
    ours = [pull for pull in pulls if (pull["head"]["repo"] or {}).get("full_name") == repository]
    sent = [pull["number"] for pull in ours if pull["state"] == "open" and move(pull["number"]) == "tests"]
    follow(move, sent)
    tell_standstill(repository, ours)
    return failed


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
