#!/usr/bin/env python3
"""Say what to work on next. Agents run this instead of choosing for themselves.

Usage: python3 pipeline/issues.py
"""
import os
import sys
from datetime import datetime, timedelta, timezone

import github
import rules
from decide import read_records

ABANDONED_AFTER = timedelta(hours=6)


def next_issue(issues, is_blocked, taken):
    """The first issue of the earliest open step that is sorted, not blocked and not being worked on."""
    sorted_in = [issue for issue in issues if issue["milestone"] and issue["milestone"]["state"] == "open"]
    step = min((issue["milestone"]["number"] for issue in sorted_in), default=None)
    for issue in sorted(sorted_in, key=lambda issue: issue["number"]):
        if issue["milestone"]["number"] == step and issue["number"] not in taken \
                and not any(label["name"] == "triage" for label in issue["labels"]) and not is_blocked(issue["number"]):
            return issue
    return None


def quiet(updated, now):
    return now - datetime.fromisoformat(updated) > ABANDONED_AFTER


def stuck(pull, records, now):
    """What an open pull request needs that nobody touched for hours, or None if it isn't stuck."""
    if pull["head"]["ref"].startswith("drill/") or not quiet(pull["updated_at"], now):
        return None
    # A decision about an older version says nothing about this one.
    state = next((record["state"] for record in records[-1:] if record["commit"] == pull["head"]["sha"]), None)
    return {
        "pass": "it passed but never merged",
        "ask": "it waits for Gus",
        "waiting": None,  # The hourly job tries it again.
    }.get(state, "finish it")


def main():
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

    def is_blocked(number):
        blockers = github.pages(f"repos/{repository}/issues/{number}/dependencies/blocked_by")
        return any(blocker["state"] == "open" for blocker in blockers)

    taken = {number for pull, _ in pulls for number in rules.mentions(pull["body"])}
    issue = next_issue(found, is_blocked, taken)
    if issue:
        newest = github.get(f"repos/{repository}/pulls?state=all&sort=updated&direction=desc&per_page=1")
        idle = all(quiet(entry["updated_at"], now) for entry in [issue, *newest])
        print(f"Next: #{issue['number']}, {issue['title']}{'. Nothing has moved for hours.' if idle else ''}")
    else:
        print("No issue is ready. Every one is done, blocked, being worked on or still waiting to be sorted.")


if __name__ == "__main__":
    sys.exit(main())
