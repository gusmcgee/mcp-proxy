#!/usr/bin/env python3
"""Review the whole codebase at the end of a build step, and file what it finds as issues to be sorted.

Usage: step_review.py review REPO    asks Claude and writes step.json. Its job holds the token and can't write.
       step_review.py file           files the issues. Its job can write and holds no token.
Reads REPOSITORY and RUN.
"""
import json
import os
import sys
from pathlib import Path

import github
import review
from decide import BOT, plain

LIST = {"type": "array", "items": review.TEXT}
SCHEMA = {
    "type": "object",
    "required": ["findings"],
    "additionalProperties": False,
    "properties": {"findings": {"type": "array", "maxItems": 10, "items": {
        "type": "object",
        "required": ["title", "why", "places"],
        "additionalProperties": False,
        "properties": {"title": review.TEXT, "why": review.TEXT, "places": LIST},
    }}},
}


def reported(issues):
    """Titles of open issues, but none that a stranger wrote, because a title could give orders."""
    return [
        issue["title"] for issue in issues
        if "pull_request" not in issue and (issue["user"]["login"] == BOT or issue["author_association"] in ("OWNER", "MEMBER", "COLLABORATOR"))
    ]


def write_prompt(design, house_rules, known):
    listed = "\n".join(f"- {title}" for title in known) or "Nothing."
    return f"# Design\n\n{design}\n\n# CLAUDE.md\n\n{house_rules}\n\n# Already reported\n\n{listed}"


def write_issue(finding, run):
    places = "\n".join(f"- {plain(place)}" for place in finding["places"])
    body = f"{plain(finding['why'])}\n\n{places}\n\nFound by [the review at the end of a step]({run}). It waits to be sorted: give it a milestone and remove the label, or close it."
    return {"title": plain(finding["title"])[:200], "body": body, "labels": ["triage"]}


def ask(repository, repo):
    config = json.loads((review.HERE / "config.json").read_text())
    design = "\n\n".join(Path(repo, path).read_text() for path in config["design"])
    known = reported(github.pages(f"repos/{repository}/issues?state=open"))
    prompt = write_prompt(design, Path(repo, "CLAUDE.md").read_text(), known)
    status, output = review.ask_claude((review.HERE / "reviewers/step.md").read_text(), prompt, SCHEMA, repo)
    if status != "done":
        sys.exit(f"The review didn't finish ({status}). Run it again later.")
    print(json.dumps(output, indent=2))
    Path("step.json").write_text(json.dumps(output))


def main(mode, *repo):
    repository = os.environ["REPOSITORY"]
    if mode == "review":
        return ask(repository, *repo)
    for finding in json.loads(Path("step.json").read_text())["findings"]:
        print(github.call("POST", f"repos/{repository}/issues", write_issue(finding, os.environ["RUN"]))["html_url"])


if __name__ == "__main__":
    main(*sys.argv[1:])
