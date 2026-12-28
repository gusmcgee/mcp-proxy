#!/usr/bin/env python3
"""Say what to work on next. Agents run this instead of choosing for themselves.

Usage: python3 pipeline/issues.py [--take]
--take marks the issue, so no other thread starts on it before its pull request is there. description.py then takes
the mark off again. Without a pull request it counts for as long as ABANDONED_AFTER.
"""
import os
import sys
from datetime import datetime, timedelta, timezone

import github
import rules
from decide import BOT, read_records

ABANDONED_AFTER = timedelta(hours=6)  # A thread can also be silent because it waits for the plan's five-hour limit.
TAKEN = "taken"


def has_label(issue, name):
    return any(label["name"] == name for label in issue["labels"])


def is_ours(issue):
    """A stranger's issue must not decide what agents work on, because its text could give orders."""
    return issue["user"]["login"] == BOT or issue["author_association"] in ("OWNER", "MEMBER", "COLLABORATOR")


def current_step(issues):
    """The earliest step that still has an open issue, or None."""
    return min((issue["milestone"] for issue in issues if issue["milestone"]), key=lambda step: step["number"], default=None)


def next_issue(issues, is_blocked, taken):
    """The first issue of the current step that is sorted, not blocked and not being worked on."""
    step = current_step(issues)
    for issue in sorted(issues, key=lambda issue: issue["number"]):
        if issue["milestone"] and issue["milestone"]["number"] == step["number"] and issue["number"] not in taken \
                and not has_label(issue, "triage") and not is_blocked(issue["number"]):
            return issue
    return None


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
    }.get(state, "finish it")


def main(*options):
    repository = os.environ.get("REPOSITORY", "gusmcgee/mcp-proxy")
    pulls = [
        (pull, read_records(github.pages(f"repos/{repository}/issues/{pull['number']}/comments")))
        for pull in github.pages(f"repos/{repository}/pulls?state=open")
        # A stranger's copy must not decide what agents work on.
        if (pull["head"]["repo"] or {}).get("full_name") == repository
    ]
    now = datetime.now(timezone.utc)
    for pull, records in pulls:
        need = stuck(pull, records, now)
        if need:
            print(f"First: pull request #{pull['number']}, {pull['title']}. Nobody has touched it for hours: {need}.")

    found = [issue for issue in github.pages(f"repos/{repository}/issues?state=open") if "pull_request" not in issue]

    due = between_steps(found, github.pages(f"repos/{repository}/milestones?state=open"))
    if due:
        print(f"First: {due}")
        return

    def is_blocked(number):
        blockers = github.pages(f"repos/{repository}/issues/{number}/dependencies/blocked_by")
        return any(blocker["state"] == "open" for blocker in blockers)

    taken = {number for pull, _ in pulls for number in rules.mentions(pull["body"])}
    taken |= {issue["number"] for issue in found if has_label(issue, TAKEN) and not quiet(issue["updated_at"], now)}
    issue = next_issue(found, is_blocked, taken)
    if issue:
        if "--take" in options:
            labels = f"repos/{repository}/issues/{issue['number']}/labels"
            if has_label(issue, TAKEN):  # Setting it again would change nothing, not even when the issue last moved.
                github.call("DELETE", f"{labels}/{TAKEN}")
            github.call("POST", labels, {"labels": [TAKEN]}, repeat=True)
        print(f"Next: #{issue['number']}, {issue['title']}")
    else:
        print("No issue is ready. Every one is done, blocked, being worked on or still waiting to be sorted.")


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
