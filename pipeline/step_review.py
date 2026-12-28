#!/usr/bin/env python3
"""Review the whole codebase at the end of a build step, and file what it finds as issues to be sorted.

A step's milestone is closed once its review is filed. That is the record that the review took place.

Usage: step_review.py review REPO    asks Claude and writes step.json. Its job holds the token and can't write.
       step_review.py file           files the issues. Its job can write and holds no token.
Reads REPOSITORY, REF (what is reviewed) and RUN.
"""
import json
import os
import sys
from pathlib import Path

import github
import review
from decide import plain
from issues import finished, is_ours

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
    return [issue["title"] for issue in issues if "pull_request" not in issue and is_ours(issue)]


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
    # Taken now, because a step that ends while Claude reads isn't in what it reads. Another branch is only a trial.
    steps = finished(github.pages(f"repos/{repository}/milestones?state=open")) if os.environ["REF"] == "main" else []
    if os.environ["REF"] == "main" and not steps:
        print("No step waits for its review.")
        Path("step.json").write_text(json.dumps({"findings": [], "steps": []}))
        return
    known = reported(github.pages(f"repos/{repository}/issues?state=open"))
    prompt = write_prompt(design, Path(repo, "CLAUDE.md").read_text(), known)
    whole, security = ((review.HERE / f"reviewers/{name}.md").read_text() for name in ("step", "security"))
    findings = []
    for instructions in (whole, f"{whole}\n\nAnother reviewer looks for all of that. You look only for this:\n\n{security}"):
        status, output = review.ask_claude(instructions, prompt, SCHEMA, repo)
        if status != "done":
            sys.exit(f"The review didn't finish ({status}). Run it again later.")
        findings += output["findings"]
    print(json.dumps(findings, indent=2))
    Path("step.json").write_text(json.dumps({"findings": findings, "steps": [step["number"] for step in steps]}))


def main(mode, *repo):
    repository = os.environ["REPOSITORY"]
    if mode == "review":
        return ask(repository, *repo)
    left = json.loads(Path("step.json").read_text())
    for finding in left["findings"]:
        print(github.call("POST", f"repos/{repository}/issues", write_issue(finding, os.environ["RUN"]))["html_url"])
    for step in left["steps"]:
        github.call("PATCH", f"repos/{repository}/milestones/{step}", {"state": "closed"}, repeat=True)


if __name__ == "__main__":
    main(*sys.argv[1:])
