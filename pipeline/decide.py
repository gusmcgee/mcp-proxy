#!/usr/bin/env python3
"""Turn everything that was found into one decision, and say it on the pull request.

Reads REPOSITORY, PULL, COMMIT and RUN, and what the earlier jobs left behind.
"""
import base64
import json
import os
import re
import sys
from pathlib import Path

import github

BOT = "github-actions[bot]"
# Only at the very end of a comment, because the text above it can quote the change.
RECORD = re.compile(r"<!-- pipeline ([A-Za-z0-9+/=]+) -->\s*\Z")

# Nothing is enforced yet, so it says what it would do.
HEADINGS = {
    "pass": "Would merge",
    "ask": "Would ask Gus",
    "blocked": "Would block",
    "broken": "Couldn't be judged",
}


def write_record(record):
    return f"<!-- pipeline {base64.b64encode(json.dumps(record).encode()).decode()} -->"


def read_records(comments):
    """Return the record of every earlier decision, oldest first."""
    records = []
    for comment in comments:
        match = RECORD.search(comment["body"] or "")
        if match and comment["user"]["login"] == BOT:
            records.append(json.loads(base64.b64decode(match[1])))
    return records


def read_result(name, commit):
    """Return what an earlier job found about this commit, or None if it left nothing usable."""
    try:
        result = json.loads(Path(f"{name}.json").read_text())
        return result if result["commit"] == commit else None
    except (OSError, ValueError, KeyError, TypeError):
        return None


def decide(gate, old_tests, run):
    if gate is None or old_tests is None:
        reason = f"The pipeline itself [failed]({run}). That isn't a pass, and it isn't this change's fault."
        return {"state": "broken", "reasons": [reason]}
    verdict = gate["verdict"]
    if verdict["blocked"]:
        return {"state": "blocked", "reasons": verdict["blocked"]}
    if ask := verdict["ask"] + old_tests["ask"]:
        return {"state": "ask", "reasons": ask}
    return {"state": "pass", "reasons": []}


def comment(decision, commit, gate):
    # The base belongs to the result: a pass for one branch says nothing about another.
    record = {"state": decision["state"], "commit": commit, **{key: (gate or {}).get(key) for key in ("base", "patch")}}
    lines = [f"**{HEADINGS[decision['state']]}** `{commit[:7]}`"]
    reasons = decision["reasons"]
    if reasons:
        shown = [f"- {reason}" for reason in reasons[:10]]
        if len(reasons) > 10:
            shown.append(f"- And {len(reasons) - 10} more.")
        lines.append("\n".join(shown))
    lines.append(write_record(record))
    return "\n\n".join(lines)


def main():
    repository, number, commit = (os.environ[name] for name in ("REPOSITORY", "PULL", "COMMIT"))
    # A commit pushed while this ran gets its own run.
    if github.get(f"repos/{repository}/pulls/{number}")["head"]["sha"] != commit:
        print("The pull request has a newer commit, so this result is dropped.")
        return
    gate, old_tests = read_result("gate", commit), read_result("old-tests", commit)
    text = comment(decide(gate, old_tests, os.environ["RUN"]), commit, gate)
    print(text)
    github.call("POST", f"repos/{repository}/issues/{number}/comments", {"body": text})


if __name__ == "__main__":
    sys.exit(main())
