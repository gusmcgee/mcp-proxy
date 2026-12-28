#!/usr/bin/env python3
"""Turn everything that was found into one decision, and say it on the pull request.

Reads REPOSITORY, PULL, COMMIT, RUN and JOBS (how each job ended), and what the earlier jobs left behind.
"""
import base64
import hashlib
import json
import os
import re
import sys
import time
import zlib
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
TRIES = 5  # when the judgment itself keeps crashing
LONGEST_SLEEP = 5 * 3600  # GitHub stops a job after six hours. Only a weekly limit takes longer, and then it's tried again.


def pause(state, resets, now, crashes=0):
    """How many seconds to wait before trying again. `resets` says when the plan's limit does, if that's known."""
    if state == "waiting":
        return 3000 if resets is None else min(max(resets - int(now), 0) + 60, LONGEST_SLEEP)
    # Five minutes, then three times as long each time, because an outage of Claude or GitHub can last for hours.
    return min(300 * 3 ** crashes, LONGEST_SLEEP) if state == "broken" else 0


def mark(reason):
    """A short stand-in for a reason, to recognise it later."""
    return hashlib.sha256(reason.encode()).hexdigest()[:12]


def write_record(record):
    return f"<!-- pipeline {base64.b64encode(zlib.compress(json.dumps(record).encode())).decode()} -->"


def read_records(comments):
    """Return the record of every earlier decision, oldest first."""
    records = []
    for comment in comments:
        match = RECORD.search(comment["body"] or "")
        if match and comment["user"]["login"] == BOT:
            records.append(json.loads(zlib.decompress(base64.b64decode(match[1]))))
    return records


def read_result(name, commit):
    """Return what an earlier job found about this commit, or None if it left nothing usable."""
    try:
        result = json.loads(Path(f"{name}.json").read_text())
        return result if result["commit"] == commit else None
    except (OSError, ValueError, KeyError, TypeError):
        return None


def read_results(commit, jobs):
    """What each job left behind. A job that failed may have left something from an earlier try."""
    left = {"old-tests": "old-tests", "proofs": "proof", "confirmed": "confirm",
            **{f"review-{name}": "review" for name in ("code", "security", "validator")}}
    return {name: read_result(name, commit) if jobs.get(job, {}).get("result") == "success" else None for name, job in left.items()}


def round_number(history, commit):
    """How many versions in a row were blocked, counting this one."""
    blocked = {commit}
    for record in history:
        if record["state"] == "pass":
            blocked = {commit}
        elif record["state"] == "blocked" or record["state"] == "ask" and record.get("open"):
            blocked.add(record["commit"])
    return len(blocked)


def decide(gate, found, run):
    """`found` holds what each later job left behind, or None where it left nothing."""
    def result(state, reasons=(), **more):
        return {"state": state, "reasons": list(reasons), "findings": [], "remarks": [], "app": None, "later": [], **more}

    def broken(what):
        return result("broken", [f"{what} didn't finish ([log]({run})). That isn't a pass, and it isn't this change's fault."])

    if gate is None:
        return broken("The first step")
    verdict = gate["verdict"]
    if verdict["blocked"]:
        return result("blocked", verdict["blocked"], findings=gate["open"])
    if found["old-tests"] is None:
        return broken("The run of the old tests")

    ask = [reason for reason in verdict["ask"] if mark(reason) not in gate["approved"]]
    if not verdict["reviewers"]:
        return result("ask" if ask else "pass", ask)

    reviews = {name: found[f"review-{name}"] for name in verdict["reviewers"]}
    for name, review in reviews.items():
        if review is None or review["status"] == "crashed":
            return broken(f"The {name} reviewer")
    too_long = result("blocked", ["It's too long for a reviewer to read, tests included. Split it."], findings=gate["open"])
    statuses = {review["status"] for review in reviews.values()}
    if "limit" in statuses:
        return result("waiting", resets=max((review.get("resets") or 0 for review in reviews.values()), default=0) or None)
    if "long" in statuses:
        return too_long
    if found["proofs"] is None:
        return broken("The proof step")
    proofs = found["proofs"]["proofs"]
    answers = {}
    if any(proof["ask"] for proof in proofs):
        confirmed = found["confirmed"]
        if confirmed is None or confirmed["status"] == "crashed":
            return broken("The second reviewer")
        if confirmed["status"] == "limit":
            return result("waiting", resets=confirmed.get("resets"))
        if confirmed["status"] == "long":
            return too_long
        answers = {answer["number"]: answer for answer in confirmed["answers"]}

    reasons, findings, remarks = [], [], []
    for number, proof in enumerate(proofs):
        finding = proof["finding"]
        if proof["ask"] and answers[number]["wanted"]:
            findings.append({**finding, "output": proof["output"]})
            if finding["reviewer"] == "script":  # It listed every edited test. The reviewer says which one matters.
                findings[-1]["why"] = answers[number]["why"]
        elif proof["ask"]:
            remarks.append({**finding, "note": answers[number]["why"]})
        elif proof["missing"]:
            findings.append(finding)
            reasons.append(f"The problem that `{finding['test']['name']}` shows is gone. Add that test to the project, so it can't come back.")
        elif finding["reviewer"] != "earlier":
            remarks.append({**finding, "note": "Its test passes."})
    tried_enough = round_number(gate["history"], gate["commit"]) >= ASK_GUS
    app = found["proofs"].get("app") or next((review["log"] for review in reviews.values() if review["status"] == "app"), None)
    if app:
        # Whatever needed the running app wasn't checked, so what was open stays open.
        known = [finding["title"] for finding in findings]
        findings += [finding for finding in gate["open"] if finding["title"] not in known]
        if tried_enough:
            return result("ask", [*ask, f"The app doesn't start, after {ASK_GUS} tries."], findings=findings, remarks=remarks, app=app)
        return result("blocked", reasons, findings=findings, remarks=remarks, app=app, later=ask)
    # Something found just now is the author's turn, however many other problems were fixed before.
    stuck = [f"This problem is still there after {ASK_GUS} tries: {plain(finding['title'])}" for finding in findings if finding["reviewer"] == "earlier"]
    if stuck and tried_enough:
        return result("ask", ask + stuck, findings=findings, remarks=remarks)
    if findings:
        return result("blocked", reasons, findings=findings, remarks=remarks, later=ask)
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
        parts.append(folded("The test", fenced(finding["test"]["code"], {"rust": "rust", "browser": "js"}[kind])))
    if finding.get("output"):
        parts.append(folded("What the test printed", fenced(finding["output"][-1000:])))
    return "\n\n".join(parts)


def show_findings(findings):
    """As many in full as fit, and the title of every other one."""
    shown, left = [], 30000
    for finding in findings:
        text = show_finding(finding)
        if len(text) > left:
            text = f"### {plain(finding['title'])[:300]}\n\n_The rest is too long to show here. It comes back in full once the ones above are fixed._"
        shown.append(text)
        left -= len(text)
    return shown


def make_record(decision, commit, gate):
    if not gate:
        return {"state": decision["state"], "commit": commit}
    state, findings = decision["state"], decision["findings"]
    kept = [{key: value for key, value in finding.items() if key != "output"} for finding in findings]
    record = {
        "state": state, "commit": commit, "base": gate["base"], "patch": gate["patch"],
        "approved": gate["approved"] + ([mark(reason) for reason in decision["reasons"]] if state == "ask" else []),
        # Found and not yet fixed. It stays until its test passes or a second reviewer lets it go.
        "open": kept if state in ("pass", "ask") or kept else gate["open"],
    }
    if decision["app"]:
        record["app"] = "broken"  # So nothing that needed it was judged.
    # Only absurdly long tests get here. The next review reads everything again.
    while record["open"] and len(write_record(record)) > 20000:
        record["open"].pop()
    return record


def count_crashes(history, commit):
    return sum((record["state"], record["commit"]) == ("broken", commit) for record in history)


def comment(decision, commit, gate, run, history=()):
    """`history` is for when there is no gate to read it from."""
    state, findings = decision["state"], decision["findings"]
    lines = [f"**{HEADINGS[state]}** `{commit[:7]}`"]
    if decision["reasons"]:
        shown = [f"- {reason[:500]}" for reason in decision["reasons"][:10]]
        if len(decision["reasons"]) > 10:
            shown.append(f"- And {len(decision['reasons']) - 10} more.")
        lines.append("\n".join(shown))
    if state == "ask":
        with_it = " **with the problem below still in it**" if findings or decision["app"] else ""
        lines.append(f"**Yes:** open [this run]({run}), press **Review deployments** and approve. It merges{with_it}, and nothing is deployed: that's only GitHub's name for the button.")
        lines.append("**No, or a question:** say so in the project chat.")
        lines.append("If you wrote this, don't push to it, update it or edit it until Gus answers. That would ask Gus again. It's brought up to date by itself afterwards.")
    if decision["app"]:
        lines.append("### The app doesn't start\n\nIf this looks like a network problem, run the Review workflow again for this branch.")
        lines.append(fenced(decision["app"][-3000:]))
    lines += show_findings(findings)
    if any(finding["test"]["kind"] == "rust" for finding in findings):
        lines.append("Fix the cause, and add each Rust test to the project's tests so the problem can't come back. If one doesn't run, correct it first. For a pipeline script, write the same test in Python and call it `test_` and the same name.")
    if state == "ask" and findings:
        lines.append("**If you wrote this, stop here. Ask Gus one plain question about what to do.**")
    if decision["later"]:
        lines.append("Once that's fixed, this still needs Gus's answer:\n\n" + "\n".join(f"- {reason[:500]}" for reason in decision["later"][:10]))
    if state == "blocked":
        number = round_number(gate["history"], commit)
        if number >= FRESH_AGENT:
            lines.append(f"**Blocked {number} times in a row. If you wrote the last versions, stop and ask the coordinator to start a fresh thread on this pull request.**")
        else:
            lines.append(f"Blocked round {number}. Push a fix, and it's judged again.")
    if state == "broken" and count_crashes(gate["history"] if gate else history, commit) + 1 >= TRIES:
        lines.append(f"This happened {TRIES} times, so it isn't tried again. Claude or GitHub may be down, or the pipeline is broken. Tell the coordinator.")
    elif state in ("waiting", "broken"):
        lines.append("Nothing to do. It's tried again automatically.")
    if decision["remarks"]:
        listed = "\n".join(f"- **{plain(each['title'])}** {plain(each['why'])} _{plain(each['note'])}_" for each in decision["remarks"])
        lines.append(folded("Remarks that don't block", listed[:8000]))
    lines.append(write_record(make_record(decision, commit, gate)))
    return "\n\n".join(lines)


def is_current(repository, number, commit, base):
    """A commit or target that changed while this ran gets its own run."""
    pull = github.get(f"repos/{repository}/pulls/{number}")
    return pull["state"] == "open" and pull["head"]["sha"] == commit and base in (None, pull["base"]["ref"])


def set_status(repository, commit, base, state, run):
    # The name holds the target, so a pass for one branch says nothing about another.
    data = {"context": f"ready for {base}", "state": STATUS[state], "description": HEADINGS[state], "target_url": run}
    github.call("POST", f"repos/{repository}/statuses/{commit}", data, repeat=True)


def is_news(state, commit, history):
    """Waiting for the plan's limit is said once, because every comment wakes the agent that watches."""
    return state != "waiting" or not history or (history[-1]["state"], history[-1]["commit"]) != (state, commit)


def publish(repository, number, commit, base, state, text, run):
    """The mark goes first. If it fails, there is no record either, and the change is judged again."""
    if base:
        set_status(repository, commit, base, state, run)
    if text:
        github.comment(repository, number, text)


def main():
    repository, number, commit, run = (os.environ[name] for name in ("REPOSITORY", "PULL", "COMMIT", "RUN"))
    gate = read_result("gate", commit)
    if not is_current(repository, number, commit, gate and gate["base"]):
        print("The pull request changed meanwhile, so this result is dropped.")
        return
    decision = decide(gate, read_results(commit, json.loads(os.environ["JOBS"])), run)
    history = gate["history"] if gate else read_records(github.pages(f"repos/{repository}/issues/{number}/comments"))
    text = comment(decision, commit, gate, run, history)
    print(text)
    news = is_news(decision["state"], commit, history)
    publish(repository, number, commit, gate and gate["base"], decision["state"], text if news else None, run)
    if gate:
        github.output("base", gate["base"])
    github.output("state", decision["state"])
    github.output("pause", pause(decision["state"], decision.get("resets"), time.time(), count_crashes(history, commit)))


if __name__ == "__main__":
    sys.exit(main())
