#!/usr/bin/env -S uv run --script
"""Turn what the rules and the reviewers found into one decision, and say it on the pull request.

Usage: decide.py            reads GATE, and REVIEWED (how the reviewers' job ended and what each one answered)
       decide.py approved   after the maintainer pressed the button
Both read REPOSITORY, PULL, COMMIT, BASE and RUN.
"""
import json
import os
import re
import sys

import github

BOT = "github-actions[bot]"
# What GitHub shows next to the merge button. Only "success" lets it merge.
STATUS = {"running": "pending", "Passed": "success", "Blocked": "failure", "Waits for the maintainer": "pending", "Couldn't be judged": "error"}


def read(text):
    """What a reviewer answered, or None if that isn't a whole answer."""
    try:
        answer = json.loads(text)
        whole = isinstance(answer.get("findings"), list) or isinstance(answer.get("failed"), str)
        return answer if whole else None
    except (ValueError, AttributeError):
        return None


def decide(gate, reviewed):
    """Return (the decision, its reasons, the findings that block, those that don't)."""
    if gate is None:
        return "Couldn't be judged", ["The first step didn't finish."], [], []
    verdict = gate["verdict"]
    if verdict["blocked"]:
        return "Blocked", verdict["blocked"], [], []
    answers = {name: read(reviewed["outputs"].get(name, "")) for name in verdict["reviewers"]}
    missing = [name for name, answer in answers.items() if answer is None]
    if verdict["reviewers"] and (missing or reviewed["result"] != "success"):
        return "Couldn't be judged", [f"Not every reviewer finished: {', '.join(missing or answers)}. That isn't a pass, and it isn't this change's fault."], [], []

    found = [finding for answer in answers.values() for finding in answer.get("findings", [])]
    # One that the second reviewer never looked at blocks.
    blocking = [finding for finding in found if finding.get("wanted", True)]
    remarks = [finding for finding in found if finding not in blocking]
    blocking += [{"title": answer["failed"], "why": "So it couldn't be reviewed.", "rule": "", "line_text": "", "log": answer["log"]} for answer in answers.values() if "failed" in answer]
    if blocking:
        return "Blocked", [], blocking, remarks
    return "Waits for the maintainer" if verdict["ask"] else "Passed", verdict["ask"], [], remarks


def plain(text):
    """Someone else's words, on one line, without notifying anyone or adding markup."""
    return " ".join(text.split()).replace("@", "@\u200b").replace("<", "&lt;")


def fenced(text):
    fence = "`" * max(3, 1 + max(map(len, re.findall("`+", text)), default=0))
    return f"{fence}\n{text}\n{fence}"


def folded(summary, text):
    return f"<details><summary>{summary}</summary>\n\n{text}\n\n</details>"


def show_finding(finding):
    parts = [f"### {plain(finding['title'])}", plain(finding["why"])]
    if finding["rule"]:
        parts.append(f"> {plain(finding['rule'])}")
    if finding["line_text"]:
        parts.append(fenced(f"{finding['file']}: {finding['line_text'].strip()}"))
    if finding.get("log"):
        parts.append(fenced(finding["log"][-3000:]))
    return "\n\n".join(parts)


def comment(decision, reasons, blocking, remarks, commit, run):
    lines = [f"**{decision}** `{commit[:7]}`"]
    if reasons:
        lines.append("\n".join(f"- {reason}" for reason in reasons[:20]))
    if decision == "Waits for the maintainer":
        lines.append(f"**Yes:** open [this run]({run}), press **Review deployments** and approve. It merges, and nothing is deployed: that's only GitHub's name for the button.")
        lines.append("**No, or a question:** say so in the project chat.")
        lines.append("If you wrote this, don't push to it or edit it until the maintainer answers. That would ask again.")
    if decision == "Couldn't be judged":
        lines.append(f"[The run]({run}) says why. If you wrote this, start the review again as CLAUDE.md says. The Claude plan's limit may have to reset first.")
    lines += map(show_finding, blocking)
    if blocking:
        lines.append("Fix the cause, and add a test for each that fails without the fix, so the problem can't come back. If a finding is wrong, say why in the description.")
    if remarks:
        listed = "\n".join(f"- **{plain(each['title'])}** {plain(each['why'])} _{plain(each['note'])}_" for each in remarks)
        lines.append(folded("Thrown out by the second reviewer", listed))
    text = "\n\n".join(lines)
    # GitHub takes 65,536 characters.
    return text if len(text) < 60000 else f"{text[:60000]}\n\n_The rest is too long to show._"


def tests_of(repository, number, commit, base):
    """How the newest tests ended, or None if the pull request isn't what was judged any more.

    An edited description or target starts the tests again, and a new review after them.
    """
    pull, tests = github.get(f"repos/{repository}/pulls/{number}"), github.newest_tests(repository, commit)
    same = pull["state"] == "open" and pull["head"]["sha"] == commit and pull["base"]["ref"] == base
    return tests["conclusion"] if same and tests else None


def set_status(repository, commit, base, decision, run):
    # The name holds the target, so a pass for one branch says nothing about another.
    data = {"context": f"ready for {base}", "state": STATUS[decision], "description": decision, "target_url": run}
    github.call("POST", f"repos/{repository}/statuses/{commit}", data, repeat=True)


def main(*mode):
    repository, number, commit, base, run = (os.environ[name] for name in ("REPOSITORY", "PULL", "COMMIT", "BASE", "RUN"))
    tests = tests_of(repository, number, commit, base)
    if mode:
        found = ("Passed", [], [], [])
        text = f"**Approved by the maintainer** `{commit[:7]}`"
    else:
        found = decide(json.loads(os.environ["GATE"] or "null"), json.loads(os.environ["REVIEWED"]))
        text = comment(*found, commit, run)
    print(text)
    if not tests or tests != "success" and found[0] in ("Passed", "Waits for the maintainer"):
        print("The pull request changed meanwhile, so this doesn't count any more.")
        return
    set_status(repository, commit, base, found[0], run)
    github.output("decision", found[0])  # Before the comment, so that the maintainer's button is there even if that fails.
    github.comment(repository, number, text)


if __name__ == "__main__":
    main(*sys.argv[1:])
