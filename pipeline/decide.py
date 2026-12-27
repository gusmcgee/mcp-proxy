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

HEADINGS = {
    "pass": "Passed",
    "ask": "Waits for Gus",
    "blocked": "Blocked",
    "waiting": "Waits for the Claude plan's limit to reset",
    "broken": "Couldn't be judged",
}
STATUS = {"pass": "success", "blocked": "failure", "ask": "pending", "waiting": "pending", "broken": "pending"}
FRESH_AGENT, ASK_GUS = 3, 5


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


def round_number(history, commit):
    """How many versions in a row were blocked, counting this one."""
    blocked = {commit}
    for record in history:
        if record["state"] == "pass":
            blocked = {commit}
        elif record["state"] == "blocked":
            blocked.add(record["commit"])
    return len(blocked)


def decide(gate, found, run):
    """`found` holds what each later job left behind, or None where it left nothing."""
    def result(state, reasons=(), **more):
        return {"state": state, "reasons": list(reasons), "findings": [], "remarks": [], **more}

    def broken(what):
        return result("broken", [f"{what} didn't finish ([log]({run})). That isn't a pass, and it isn't this change's fault."])

    if gate is None:
        return broken("The first step")
    verdict = gate["verdict"]
    if verdict["blocked"]:
        return result("blocked", verdict["blocked"], findings=gate["open"])
    if found["old-tests"] is None:
        return broken("The run of the old tests")

    remarks = []
    if verdict["reviewers"]:
        reviews = {name: found[f"review-{name}"] for name in verdict["reviewers"]}
        for name, review in reviews.items():
            if review is None or review["status"] == "crashed":
                return broken(f"The {name} reviewer")
        if any(review["status"] == "limit" for review in reviews.values()):
            return result("waiting")
        if found["proofs"] is None:
            return broken("The proof step")
        proofs = found["proofs"]["proofs"]
        proven = [proof for proof in proofs if proof["proven"]]
        answers = {}
        if any(proof["finding"]["reviewer"] != "earlier" for proof in proven):
            confirmed = found["confirmed"]
            if confirmed is None or confirmed["status"] == "crashed":
                return broken("The second reviewer")
            if confirmed["status"] == "limit":
                return result("waiting")
            answers = {answer["number"]: answer for answer in confirmed["answers"]}
        findings = []
        for number, proof in enumerate(proofs):
            earlier = proof["finding"]["reviewer"] == "earlier"
            if proof["proven"] and (earlier or answers[number]["wanted"]):
                findings.append({**proof["finding"], "output": proof["output"]})
            elif not earlier:
                remarks.append({**proof["finding"], "note": answers[number]["why"] if proof["proven"] else "Not proven."})
        if findings:
            return result("blocked", findings=findings, remarks=remarks)
    ask = [reason for reason in verdict["ask"] + found["old-tests"]["ask"] if reason not in gate["approved"]]
    return result("ask" if ask else "pass", ask, remarks=remarks)


def plain(text):
    """Someone else's words, on one line, without notifying anyone or adding markup."""
    return " ".join(text.split()).replace("@", "@\u200b").replace("<", "&lt;")


def fenced(text, language=""):
    fence = "`" * max(3, 1 + max(map(len, re.findall("`+", text)), default=0))
    return f"{fence}{language}\n{text}\n{fence}"


def folded(summary, text):
    return f"<details><summary>{summary}</summary>\n\n{text}\n\n</details>"


def show_finding(finding):
    parts = [f"### {plain(finding['title'])}", plain(finding["why"])]
    if finding["rule"]:
        parts.append(f"> {plain(finding['rule'])}")
    if finding["line_text"]:
        parts.append(fenced(f"{finding['file']}: {finding['line_text'].strip()}"))
    kind = finding["test"]["kind"]
    if kind != "none":
        parts.append(folded("The test that fails", fenced(finding["test"]["code"][:4000], {"rust": "rust", "browser": "js"}[kind])))
    if finding.get("output"):
        parts.append(folded("How it fails", fenced(finding["output"][-1000:])))
    return "\n\n".join(parts)


def comment(decision, commit, gate, run):
    state, findings = decision["state"], decision["findings"]
    gate = gate or {"base": None, "patch": None, "history": [], "open": [], "approved": []}
    record = {
        "state": state, "commit": commit, "base": gate["base"], "patch": gate["patch"],
        "approved": gate["approved"] + (decision["reasons"] if state == "ask" else []),
        # Found and not yet fixed. It stays until its proof no longer holds.
        "open": [] if state in ("pass", "ask") else
        [{key: value for key, value in finding.items() if key != "output"} for finding in findings] or gate["open"],
    }
    while len(json.dumps(record["open"])) > 18000:
        record["open"].pop()

    lines = [f"**{HEADINGS[state]}** `{commit[:7]}`"]
    if decision["reasons"]:
        shown = [f"- {reason}" for reason in decision["reasons"][:10]]
        if len(decision["reasons"]) > 10:
            shown.append(f"- And {len(decision['reasons']) - 10} more.")
        lines.append("\n".join(shown))
    if state == "ask":
        lines.append(f"Gus: if that's fine, open [this run]({run}), press **Review deployments** and approve.")
    if state == "blocked":
        lines += [show_finding(finding) for finding in findings[:5]] if not decision["reasons"] else []
        number = round_number(gate["history"], commit)
        if any(finding["test"]["kind"] == "rust" for finding in findings):
            lines.append("Fix the cause, and add each failing Rust test to the project's tests so the problem can't come back.")
        if number >= ASK_GUS:
            lines.append(f"**Blocked {number} times in a row. Stop here and ask Gus one plain question about what to do.**")
        elif number >= FRESH_AGENT:
            lines.append(f"**Blocked {number} times in a row. If you wrote the last versions, stop and ask the coordinator to start a fresh thread on this pull request.**")
        else:
            lines.append(f"Blocked round {number}. Push a fix to start over.")
    if state in ("waiting", "broken"):
        lines.append("Nothing to do. It's tried again automatically.")
    if decision["remarks"]:
        listed = "\n".join(f"- **{plain(each['title'])}** {plain(each['why'])} _{plain(each['note'])}_" for each in decision["remarks"])
        lines.append(folded("Remarks that don't block", listed[:8000]))
    lines.append(write_record(record))
    return "\n\n".join(lines)


def is_current(repository, number, commit, base):
    """A commit or target that changed while this ran gets its own run."""
    pull = github.get(f"repos/{repository}/pulls/{number}")
    return pull["state"] == "open" and pull["head"]["sha"] == commit and base in (None, pull["base"]["ref"])


def set_status(repository, commit, base, state, run):
    # The name holds the target, so a pass for one branch says nothing about another.
    data = {"context": f"ready for {base}", "state": STATUS[state], "description": HEADINGS[state], "target_url": run}
    github.call("POST", f"repos/{repository}/statuses/{commit}", data)


def main():
    repository, number, commit, run = (os.environ[name] for name in ("REPOSITORY", "PULL", "COMMIT", "RUN"))
    gate = read_result("gate", commit)
    if not is_current(repository, number, commit, gate and gate["base"]):
        print("The pull request changed meanwhile, so this result is dropped.")
        return
    names = ["old-tests", "proofs", "confirmed", *(f"review-{name}" for name in ("code", "security", "validator"))]
    decision = decide(gate, {name: read_result(name, commit) for name in names}, run)
    text = comment(decision, commit, gate, run)
    print(text)
    github.call("POST", f"repos/{repository}/issues/{number}/comments", {"body": text})
    if gate:
        set_status(repository, commit, gate["base"], decision["state"], run)
        github.output("base", gate["base"])
    github.output("state", decision["state"])


if __name__ == "__main__":
    sys.exit(main())
