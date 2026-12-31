#!/usr/bin/env -S uv run --script
import json
import os
import time
from pathlib import Path
from urllib.parse import quote

import decide
import description
import github
import rules

ROOT = Path(__file__).resolve().parents[2]
FITS_IN_ONE_LINUX_SETTING = 100_000


def find(get, repository, branch):
    owner = repository.split("/")[0]
    pulls = get(f"repos/{repository}/pulls?state=open&head={quote(f'{owner}:{branch}', safe='')}&base=main")
    return pulls[0] if len(pulls) == 1 else None


def read_issues(get, repository, said, base, head):
    messages = rules.git(ROOT, "log", "--format=%B", f"{base}..{head}")
    issues = {}
    for number in rules.mentions(f"{said}\n{messages}"):
        issue = get(f"repos/{repository}/issues/{number}")
        is_open = issue and issue["state"] == "open" and "pull_request" not in issue
        issues[number] = (issue["body"] or "") if is_open else None
    return issues


def text_of_closed_issues(named, issues):
    return "\n\n".join(
        f"#{number}\n{issues[number]}" for number, closes in named.items() if closes and issues.get(number)
    )


def last_findings(comments):
    found = [
        comment["body"]
        for comment in comments
        if comment["user"]["login"] == decide.BOT and comment["body"].startswith(decide.heading("Blocked"))
    ]
    return found[-1][:20000] if found else ""


def find_with_its_newest_commit(repository, branch, pushed):
    for wait in (5, 10, 20, 0):
        pull = find(github.get, repository, branch)
        if pull and pushed in ("", pull["head"]["sha"]):
            break
        time.sleep(wait)
    return pull


def main():
    repository, branch, run = (os.environ[name] for name in ("REPOSITORY", "BRANCH", "RUN"))
    pull = find_with_its_newest_commit(repository, branch, os.environ["PUSHED"])
    if not pull:
        print(f"Nothing to judge: {branch} doesn't have exactly one open pull request into main.")
        return

    number, head = pull["number"], pull["head"]["sha"]
    decide.set_status(repository, head, "Claude is reviewing", run)
    for name, value in {"pull": number, "commit": head}.items():
        github.output(name, value)

    config = json.loads((ROOT / ".github/pipeline/config.json").read_text())
    # GitHub's own `base.sha` of a pull request is as old as its last push.
    rules.git(ROOT, "fetch", "--no-tags", "origin", head, "+refs/heads/main:refs/pipeline/base")
    start = rules.merge_base(ROOT, "refs/pipeline/base", head)
    said = description.with_title(pull)
    issues = read_issues(github.get, repository, said, "refs/pipeline/base", head)
    change = rules.load(ROOT, "refs/pipeline/base", head, config, said, issues)
    verdict = rules.judge(change, config)
    if verdict["blocked"]:
        verdict["reviewers"] = []
    verdict["tests"] = verdict["tests"][:100]
    gate = {
        "start": start,
        "commit": head,
        "description": said[:20000],
        "verdict": verdict,
        "closes": text_of_closed_issues(rules.mentions(f"{said}\n{change.commit_messages}"), issues)[:20000],
        "unbuilt": change.new_list,
        "earlier": last_findings(github.pages(f"repos/{repository}/issues/{number}/comments")),
    }
    if len(json.dumps(gate)) > FITS_IN_ONE_LINUX_SETTING:
        gate["description"] = gate["earlier"] = gate["closes"] = "Too long to show."
    print(json.dumps(gate, indent=2))
    github.output("said", description.fingerprint_without_spacing(said))
    github.output("reviewers", verdict["reviewers"])
    github.output("gate", gate)


if __name__ == "__main__":
    main()
