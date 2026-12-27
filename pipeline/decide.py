#!/usr/bin/env python3
"""Turn everything that was found into one decision, and say it on the pull request.

Reads REPOSITORY, PULL, COMMIT and RUN, and gate.json from the first job.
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


def read_gate(path, commit, run):
    """Return what the first job found. If it left nothing behind, that is the result."""
    try:
        return json.loads(Path(path).read_text())
    except (OSError, ValueError):
        reason = f"The pipeline itself [failed]({run}). That isn't a pass, and it isn't this change's fault."
        return {"commit": commit, "patch": None, "verdict": {"broken": [reason]}}


def decide(verdict):
    for state in ("broken", "blocked", "ask"):
        if verdict.get(state):
            return {"state": state, "reasons": verdict[state]}
    return {"state": "pass", "reasons": []}


def comment(decision, gate):
    record = {"state": decision["state"], "commit": gate["commit"], "patch": gate["patch"]}
    lines = [f"**{HEADINGS[decision['state']]}** `{gate['commit'][:7]}`"]
    if decision["reasons"]:
        lines.append("\n".join(f"- {reason}" for reason in decision["reasons"]))
    lines.append(write_record(record))
    return "\n\n".join(lines)


def main():
    repository, number, commit = (os.environ[name] for name in ("REPOSITORY", "PULL", "COMMIT"))
    # A commit pushed while this ran gets its own run.
    if github.get(f"repos/{repository}/pulls/{number}")["head"]["sha"] != commit:
        print("The pull request has a newer commit, so this result is dropped.")
        return
    gate = read_gate("gate.json", commit, os.environ["RUN"])
    text = comment(decide(gate["verdict"]), gate)
    print(text)
    github.call("POST", f"repos/{repository}/issues/{number}/comments", {"body": text})


if __name__ == "__main__":
    sys.exit(main())
