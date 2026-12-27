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


def abandoned(pulls, now):
    """Open pull requests that need an agent but that nobody touched for hours. `pulls` lists (pull, records)."""
    return [
        pull for pull, records in pulls
        if not pull["head"]["ref"].startswith("drill/")
        # A decision about an older version says nothing about this one.
        and not any(record["commit"] == pull["head"]["sha"] and record["state"] in ("pass", "ask", "waiting") for record in records[-1:])
        and now - datetime.fromisoformat(pull["updated_at"]) > ABANDONED_AFTER
    ]


def main():
    repository = os.environ.get("REPOSITORY", "gusmcgee/mcp-proxy")
    pulls = [
        (pull, read_records(github.pages(f"repos/{repository}/issues/{pull['number']}/comments")))
        for pull in github.pages(f"repos/{repository}/pulls?state=open")
        # A stranger's copy must not decide what agents work on.
        if (pull["head"]["repo"] or {}).get("full_name") == repository
    ]
    for pull in abandoned(pulls, datetime.now(timezone.utc)):
        print(f"First: finish pull request #{pull['number']}, {pull['title']}. Nobody has touched it for hours.")

    found = [issue for issue in github.pages(f"repos/{repository}/issues?state=open") if "pull_request" not in issue]

    def is_blocked(number):
        blockers = github.pages(f"repos/{repository}/issues/{number}/dependencies/blocked_by")
        return any(blocker["state"] == "open" for blocker in blockers)

    taken = {number for pull, _ in pulls for number in rules.mentions(pull["body"])}
    issue = next_issue(found, is_blocked, taken)
    if issue:
        print(f"Next: #{issue['number']}, {issue['title']}")
    else:
        print("No issue is ready. Every one is done, blocked, being worked on or still waiting to be sorted.")


if __name__ == "__main__":
    sys.exit(main())
