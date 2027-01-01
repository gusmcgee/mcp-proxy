#!/usr/bin/env -S uv run --script
import json
import os
import sys

import github
from decide import plain
from issues import finished, is_ours, read_issues


def reported(issues):
    return [issue["title"] for issue in issues if issue["state"] == "open" and is_ours(issue)]


def write_issue(finding, run):
    places = "\n".join(f"- {plain(place)}" for place in finding["places"])
    body = f"{plain(finding['why'])}\n\n{places}\n\nFound by [the review at the end of a milestone]({run}). It waits to be sorted. `.github/pipeline/issues.py` says how."
    return {"title": plain(finding["title"])[:200], "body": body, "labels": [finding["kind"], "triage"]}


def start(repository):
    issues = read_issues(repository)
    github.output(
        "milestones",
        [
            milestone["number"]
            for milestone in finished(github.pages(f"repos/{repository}/milestones?state=open"), issues)
        ],
    )
    github.output("known", reported(issues))


def file(repository):
    for finding in github.handed_on("whole")["findings"]:
        print(github.call("POST", f"repos/{repository}/issues", write_issue(finding, os.environ["RUN"]))["html_url"])
    for milestone in json.loads(os.environ["MILESTONES"]):
        github.call("PATCH", f"repos/{repository}/milestones/{milestone}", {"state": "closed"}, safe_to_repeat=True)


if __name__ == "__main__":
    {"start": start, "file": file}[sys.argv[1]](os.environ["REPOSITORY"])
