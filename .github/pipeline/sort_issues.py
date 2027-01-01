#!/usr/bin/env -S uv run --script
import json
import os
import sys
import urllib.parse
from pathlib import Path

import github
from decide import plain
from issues import (
    KINDS,
    TRIAGE,
    WAITS_FOR_PLAN,
    first,
    has_label,
    is_ours,
    is_planned,
    needs_sorting,
    read_issues,
    unreleased,
)

MATERIAL = "to-sort.json"
QUESTION = "question"


def for_claude(issue):
    return {
        "number": issue["number"],
        "title": issue["title"],
        "milestone": issue["milestone"] and issue["milestone"]["number"],
        "labels": [label["name"] for label in issue["labels"]],
        "text": issue["body"],
    }


def choices(repository):
    opened, closed = (github.pages(f"repos/{repository}/milestones?state={state}") for state in ("open", "closed"))
    waiting = unreleased(closed, github.pages(f"repos/{repository}/releases"))
    return first(opened), {each["number"]: each for each in [*opened, *([waiting] if waiting else [])]}


def our_open_issues(repository):
    return {each["number"]: each for each in read_issues(repository) if each["state"] == "open" and is_ours(each)}


def waits_for_claude(issue):
    return needs_sorting(issue) and not has_label(issue, QUESTION)


def start(repository):
    issues = our_open_issues(repository).values()
    current, milestones = choices(repository)
    parts = {
        "Milestones": [
            {
                "number": each["number"],
                "title": each["title"],
                "current": each == current,
                "planned": is_planned(each),
                "waits_for_its_release": each["state"] == "closed",
                "description": each["description"],
            }
            for each in milestones.values()
        ],
        "Issues to sort": [for_claude(each) for each in issues if waits_for_claude(each)],
        "Other open issues": [for_claude(each) for each in issues if not waits_for_claude(each)],
    }
    Path(MATERIAL).write_text(json.dumps({title: json.dumps(part, indent=2) for title, part in parts.items()}))
    github.output("numbers", [each["number"] for each in issues if waits_for_claude(each)])


def leads_to(number, target, blockers_of):
    seen, left = set(), [number]
    while left:
        each = left.pop()
        if each == target:
            return True
        if each not in seen:
            seen.add(each)
            left += blockers_of(each)
    return False


def check(answer, issues, answers, milestones, blockers_of):
    if answer["milestone"] not in milestones:
        raise ValueError(f"there's no milestone {answer['milestone']} to put it in")

    def milestone_of(number):
        chosen = issues[number]["milestone"]
        return chosen["number"] if chosen else answers.get(number, {}).get("milestone")

    for blocker in answer["blocked_by"]:
        if blocker not in issues:
            raise ValueError(f"#{blocker} can't block it, because it isn't an open issue of ours")
        if (milestone_of(blocker) or float("inf")) > milestone_of(answer["number"]):
            raise ValueError(f"#{blocker} can't block it, because it comes in a later milestone or in none")
        if leads_to(blocker, answer["number"], blockers_of):
            raise ValueError(f"#{blocker} can't block it, because it waits for this one itself")


def ask(address, answer):
    text = f"This needs a decision before it can be sorted: {plain(answer['why'])}\n\nWhoever coordinates the work gives it a milestone and a label, or closes it. Or add what's missing to its text and remove the label `{QUESTION}`: then Claude sorts it again."
    github.call("POST", f"{address}/comments", {"body": text})
    github.call("POST", f"{address}/labels", {"labels": [QUESTION]})


def sort(address, issue, answer, milestones, already_linked, issues):
    for blocker in answer["blocked_by"]:
        if blocker not in already_linked:
            github.call("POST", f"{address}/dependencies/blocked_by", {"issue_id": issues[blocker]["id"]})
    milestone = issue["milestone"] or milestones[answer["milestone"]]
    held_back = has_label(issue, WAITS_FOR_PLAN)
    waits = not is_planned(milestone) and (held_back or answer["waits_for_the_plan"])
    new = [] if any(has_label(issue, kind) for kind in KINDS) else [answer["kind"]]
    if waits and not held_back:
        new.append(WAITS_FOR_PLAN)
    if new:
        github.call("POST", f"{address}/labels", {"labels": new})
    for label, is_over in ((WAITS_FOR_PLAN, not waits), (TRIAGE, True)):
        if is_over and has_label(issue, label):
            github.call("DELETE", f"{address}/labels/{urllib.parse.quote(label)}")
    if not issue["milestone"]:
        github.call("PATCH", address, {"milestone": answer["milestone"]})


def apply(repository):
    given, asked = github.handed_on("sort")["findings"], json.loads(os.environ["NUMBERS"])
    if sorted(answer["number"] for answer in given) != sorted(asked):
        raise SystemExit("Claude didn't answer once for every issue, so nothing was sorted.")
    answers, issues = {answer["number"]: answer for answer in given}, our_open_issues(repository)
    _, milestones = choices(repository)

    def linked(number):
        path = f"repos/{repository}/issues/{number}/dependencies/blocked_by"
        return [blocker["number"] for blocker in github.pages(path)]

    def blockers_of(number):
        return [*linked(number), *answers.get(number, {}).get("blocked_by", [])]

    refused = []
    for number, answer in answers.items():
        issue, address = issues.get(number), f"repos/{repository}/issues/{number}"
        if not issue or not waits_for_claude(issue):
            print(f"#{number}: someone sorted or closed it in the meantime.")
        elif answer["milestone"] is None:
            ask(address, answer)
            print(f"#{number}: needs a decision. {answer['why']}")
        else:
            try:
                check(answer, issues, answers, milestones, blockers_of)
            except ValueError as error:
                refused.append(f"#{number}: {error}.")
                continue
            sort(address, issue, answer, milestones, linked(number), issues)
            print(f"#{number}: sorted. {answer['why']}")
    if refused:
        raise SystemExit("\n".join(["Claude's answer doesn't fit, so these stay unsorted:", *refused]))


if __name__ == "__main__":
    {"start": start, "apply": apply}[sys.argv[1]](os.environ["REPOSITORY"])
