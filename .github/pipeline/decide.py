#!/usr/bin/env -S uv run --script
import json
import os
import re
import sys

import description
import github

BOT = "github-actions[bot]"
FITS_IN_A_GITHUB_COMMENT = 60_000
STATUS_NAME = "Claude's review"
STATUS = {
    "Claude is reviewing": "pending",
    "Passed": "success",
    "Blocked": "failure",
    "Waits for the maintainer": "pending",
    "Couldn't be judged": "error",
}


def read_whole_answer(text):
    try:
        answer = json.loads(text)
        whole = isinstance(answer.get("findings"), list) or isinstance(answer.get("failed"), str)
        return answer if whole else None
    except (ValueError, AttributeError):
        return None


def decide(gate, reviewed):
    if gate is None:
        return "Couldn't be judged", ["The first step didn't finish."], [], []
    verdict = gate["verdict"]
    if verdict["blocked"]:
        return "Blocked", verdict["blocked"], [], []
    answers = {name: read_whole_answer(reviewed["outputs"].get(name, "")) for name in verdict["reviewers"]}
    missing = [name for name, answer in answers.items() if answer is None]
    if missing or reviewed["result"] != "success":
        return (
            "Couldn't be judged",
            [
                f"Not every reviewer finished: {', '.join(missing or answers)}. That isn't a pass, and it isn't this change's fault."
            ],
            [],
            [],
        )

    found = [finding for answer in answers.values() for finding in answer.get("findings", [])]
    blocking = [finding for finding in found if finding.get("wanted", True)]
    remarks = [finding for finding in found if finding not in blocking]
    blocking += [
        {
            "title": answer["failed"],
            "why": "So it couldn't be reviewed.",
            "rule": "",
            "line_text": "",
            "log": answer["log"],
        }
        for answer in answers.values()
        if "failed" in answer
    ]
    if blocking:
        return "Blocked", [], blocking, remarks
    return "Waits for the maintainer" if verdict["ask"] else "Passed", verdict["ask"], [], remarks


def plain(text):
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


def heading(decision):
    return f"## {STATUS_NAME}: {decision}"


def signed(decision, commit, run):
    return f'{heading(decision)}\n\n<sub>Commit {commit[:7]}, written by [this run]({run}) of the workflow "{STATUS_NAME}".</sub>'


def comment(decision, reasons, blocking, remarks, commit, run):
    lines = [signed(decision, commit, run)]
    if reasons:
        lines.append("\n".join(f"- {reason}" for reason in reasons[:20]))
    if decision == "Waits for the maintainer":
        lines.append(
            f"**Yes:** open [this run]({run}), press **Review deployments** and approve. It merges once the tests have passed, and nothing is deployed: that's only GitHub's name for the button."
        )
        lines.append("**No, or a question:** say so in the project chat.")
        lines.append(
            "If you wrote this, don't push to it or edit it until the maintainer answers. That would ask again."
        )
    if decision == "Couldn't be judged":
        lines.append(
            f"[The run]({run}) says why. If you wrote this, start the review again as CLAUDE.md says. If the Claude plan's limit was reached, it has to reset first."
        )
    lines += map(show_finding, blocking)
    if blocking:
        lines.append(
            "Fix the cause, and add a test for each that fails without the fix, so the problem can't come back. If a finding is wrong, say why in the description."
        )
    if remarks:
        listed = "\n".join(
            f"- **{plain(each['title'])}** {plain(each['why'])} _{plain(each['note'])}_" for each in remarks
        )
        lines.append(folded("Thrown out by the second reviewer", listed))
    text = "\n\n".join(lines)
    return (
        text
        if len(text) < FITS_IN_A_GITHUB_COMMENT
        else f"{text[:FITS_IN_A_GITHUB_COMMENT]}\n\n_The rest is too long to show._"
    )


def still_waits_with(pull, commit):
    return pull["state"] == "open" and pull["head"]["sha"] == commit and pull["base"]["ref"] == "main"


def set_status(repository, commit, decision, run):
    data = {"context": STATUS_NAME, "state": STATUS[decision], "description": decision, "target_url": run}
    github.call("POST", f"repos/{repository}/statuses/{commit}", data, safe_to_repeat=True)


def main(*mode):
    repository, number, commit, run = (os.environ[name] for name in ("REPOSITORY", "PULL", "COMMIT", "RUN"))
    pull = github.get(f"repos/{repository}/pulls/{number}")
    if mode:
        found = ("Passed", [], [], [])
    else:
        answers = {file.stem: file.read_text() for file in github.HANDED_ON.glob("*.json")}
        gate = json.loads(answers.pop("gate", "null"))
        found = decide(gate, {"result": os.environ["RESULT"], "outputs": answers})
    judged = os.environ["SAID"]
    if judged and judged != description.fingerprint_without_spacing(description.with_title(pull)):
        found = ("Couldn't be judged", ["The title or the description changed after the review read it."], [], [])
    approved = mode and found[0] == "Passed"
    text = comment(*found, commit, run)
    if approved:
        text += "\n\nThe maintainer approved it."
    print(text)
    if not still_waits_with(pull, commit):
        print("The pull request changed meanwhile, so this doesn't count any more.")
        return
    set_status(repository, commit, found[0], run)
    github.output("decision", found[0])
    github.comment(repository, number, text)


if __name__ == "__main__":
    main(*sys.argv[1:])
