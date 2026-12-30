#!/usr/bin/env -S uv run --script
"""Review the whole codebase at the end of a milestone, and file what it finds as issues to be sorted.

A milestone is closed once its review is filed. That is the record that the review took place.

Usage: whole_review.py start   says which milestones wait for their review, and what is already reported
       whole_review.py file    files the issues from FINDINGS, and closes MILESTONES
Both read REPOSITORY.
"""
import json
import os
import sys

import github
from decide import plain
from issues import finished, is_ours, read_issues


def reported(issues):
    """Titles of open issues, but none that a stranger wrote, because a title could give orders."""
    return [issue["title"] for issue in issues if issue["state"] == "open" and is_ours(issue)]


def write_issue(finding, run):
    places = "\n".join(f"- {plain(place)}" for place in finding["places"])
    body = f"{plain(finding['why'])}\n\n{places}\n\nFound by [the review at the end of a milestone]({run}). It waits to be sorted. The rules for that are in CLAUDE.md."
    return {"title": plain(finding["title"])[:200], "body": body, "labels": ["triage"]}


def start(repository):
    # Taken now, because a milestone that ends while Claude reads isn't in what it reads.
    issues = read_issues(repository)
    github.output("milestones", [milestone["number"] for milestone in finished(github.pages(f"repos/{repository}/milestones?state=open"), issues)])
    github.output("known", reported(issues))


def file(repository):
    for finding in json.loads(os.environ["FINDINGS"]):
        print(github.call("POST", f"repos/{repository}/issues", write_issue(finding, os.environ["RUN"]))["html_url"])
    for milestone in json.loads(os.environ["MILESTONES"]):
        github.call("PATCH", f"repos/{repository}/milestones/{milestone}", {"state": "closed"}, repeat=True)


if __name__ == "__main__":
    {"start": start, "file": file}[sys.argv[1]](os.environ["REPOSITORY"])
