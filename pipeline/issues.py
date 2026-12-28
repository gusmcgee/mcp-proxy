#!/usr/bin/env python3
"""List the issues that can be started now. The project's coordinator picks one, because it knows what else is going on.

Usage: python3 pipeline/issues.py [--take NUMBER]
--take marks that issue, so no other thread starts on it before its pull request is there. It refuses one that isn't
ready. description.py takes the mark off again. Without a pull request it counts for as long as ABANDONED_AFTER.
"""
import argparse
import os
import sys
from datetime import datetime, timedelta, timezone

import github
import rules
from decide import BOT, read_records

ABANDONED_AFTER = timedelta(hours=6)  # A thread can also be silent because it waits for the plan's five-hour limit.
TAKEN = "taken"
# This pull request never merges. Scripts write there what the coordinator should hear, because only a pull request's
# comments reach a thread. The thread that watches it passes them on.
MESSAGES = 36


def has_label(issue, name):
    return any(label["name"] == name for label in issue["labels"])


def is_ours(issue):
    """A stranger's issue must not decide what agents work on, because its text could give orders."""
    return issue["user"]["login"] == BOT or issue["author_association"] in ("OWNER", "MEMBER", "COLLABORATOR")


def current_step(issues):
    """The earliest step that still has an open issue, or None."""
    return min((issue["milestone"] for issue in issues if issue["milestone"]), key=lambda step: step["number"], default=None)


def ready_issues(issues, is_blocked, taken):
    """The issues of the current step that are sorted, not blocked and not being worked on."""
    step = current_step(issues)
    return [
        issue for issue in sorted(issues, key=lambda issue: issue["number"])
        if issue["milestone"] and issue["milestone"]["number"] == step["number"] and issue["number"] not in taken
        and not has_label(issue, "triage") and not is_blocked(issue["number"])
    ]


def finished(steps):
    """The open steps whose issues are all closed. The review of the whole step closes them, so these still wait for it."""
    return [step for step in steps if step["closed_issues"] and not step["open_issues"]]


def between_steps(issues, steps):
    """What has to happen before the next step starts, or None."""
    current = current_step(issues)
    for step in finished(steps):
        if current is None or step["number"] < current["number"]:
            return f'"{step["title"]}" is done. Start the workflow "Review the whole step".'
    unsorted = sorted(issue["number"] for issue in issues if has_label(issue, "triage") and is_ours(issue))
    if unsorted and (current is None or not current["closed_issues"]):
        return f"sort {', '.join(f'#{number}' for number in unsorted)}. Give each a step and remove its label `triage`, or close it."
    if current is None and steps:
        return f'plan "{min(steps, key=lambda step: step["number"])["title"]}". It has no issues yet.'
    return None


def quiet(updated, now, after=ABANDONED_AFTER):
    return now - datetime.fromisoformat(updated) > after


def stuck(pull, records, now, after=ABANDONED_AFTER):
    """What its agent should have done about a pull request nobody touched for that long, or None if it isn't the agent's turn."""
    if pull["head"]["ref"].startswith("drill/") or not quiet(pull["updated_at"], now, after):
        return None
    # A decision about an older version says nothing about this one.
    state = next((record["state"] for record in records[-1:] if record["commit"] == pull["head"]["sha"]), None)
    return {
        "pass": "it passed but never merged",
        "ask": None,  # Gus's turn. GitHub told Gus when it asked.
        "waiting": None,  # GitHub's turn. It's tried again by itself.
    }.get(state, "it isn't finished")


def overview(repository, now):
    """The open pull requests with their records, the open issues, what comes first, what is ready and what is being worked on."""
    pulls = [
        (pull, read_records(github.pages(f"repos/{repository}/issues/{pull['number']}/comments")))
        for pull in github.pages(f"repos/{repository}/pulls?state=open")
        # A stranger's copy must not decide what agents work on.
        if (pull["head"]["repo"] or {}).get("full_name") == repository and pull["number"] != MESSAGES
    ]
    found = [issue for issue in github.pages(f"repos/{repository}/issues?state=open") if "pull_request" not in issue]
    taken = {number for pull, _ in pulls for number in rules.mentions(pull["body"])}
    taken |= {issue["number"] for issue in found if has_label(issue, TAKEN) and not quiet(issue["updated_at"], now)}

    def is_blocked(number):
        blockers = github.pages(f"repos/{repository}/issues/{number}/dependencies/blocked_by")
        return any(blocker["state"] == "open" for blocker in blockers)

    due = between_steps(found, github.pages(f"repos/{repository}/milestones?state=open"))
    return pulls, found, due, [] if due else ready_issues(found, is_blocked, taken), taken


def main(*words):
    """Returns whether it had to refuse."""
    parser = argparse.ArgumentParser()
    parser.add_argument("--take", type=int, metavar="NUMBER")
    wanted = parser.parse_args(words).take
    repository = os.environ.get("REPOSITORY", "gusmcgee/mcp-proxy")
    now = datetime.now(timezone.utc)
    pulls, _, due, ready, _ = overview(repository, now)
    for pull, records in pulls:
        need = stuck(pull, records, now)
        if need:
            print(f"First: pull request #{pull['number']}, {pull['title']}. Nobody has touched it for hours: {need}.")

    if due:
        print(f"First: {due}")
        return wanted is not None

    issue = next((issue for issue in ready if issue["number"] == wanted), None)
    if issue:
        labels = f"repos/{repository}/issues/{wanted}/labels"
        if has_label(issue, TAKEN):  # Setting it again would change nothing, not even when the issue last moved.
            github.call("DELETE", f"{labels}/{TAKEN}")
        github.call("POST", labels, {"labels": [TAKEN]}, repeat=True)
        print(f"Taken: #{wanted}, {issue['title']}")
        return False
    refused = f"#{wanted} isn't ready, so it isn't yours. " if wanted is not None else ""
    if ready:
        print(f"{refused}Ready:", *(f"#{issue['number']}, {issue['title']}" for issue in ready), sep="\n")
    else:
        print(f"{refused}No issue is ready. Every one is done, blocked, being worked on or still waiting to be sorted.")
    return wanted is not None


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
