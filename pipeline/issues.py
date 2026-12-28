#!/usr/bin/env python3
"""List the issues that can be started now. The project's coordinator picks one, because it knows what else is going on."""
import os
from datetime import datetime, timedelta, timezone

import github
import rules
from decide import BOT, read_records

ABANDONED_AFTER = timedelta(hours=6)  # A thread can also be silent because it waits for the plan's five-hour limit.


def has_label(issue, name):
    return any(label["name"] == name for label in issue["labels"])


def is_ours(issue):
    """A stranger's issue must not decide what agents work on, because its text could give orders."""
    return issue["user"]["login"] == BOT or issue["author_association"] in ("OWNER", "MEMBER", "COLLABORATOR")


def waits(issue):
    """It waits for the coordinator to sort it, or for its step's plan."""
    return has_label(issue, "triage")


def in_step(step, issues):
    return [issue for issue in issues if issue["milestone"] and issue["milestone"]["number"] == step["number"]]


def startable(issues):
    return [issue for issue in issues if issue["state"] == "open" and issue["milestone"] and not waits(issue)]


def first(steps):
    return min(steps, key=lambda step: step["number"], default=None)


def ready_issues(issues, is_blocked, taken):
    """The issues of the current step that are sorted, not blocked and not being worked on."""
    found = startable(issues)
    step = first(issue["milestone"] for issue in found)
    return [
        issue for issue in sorted(found, key=lambda issue: issue["number"])
        if issue["milestone"]["number"] == step["number"] and issue["number"] not in taken and not is_blocked(issue["number"])
    ]


def is_planned(step, issues):
    """An issue filed before its step was planned keeps `triage` until then, even if it gets closed."""
    return not all(map(waits, in_step(step, issues)))


def finished(steps, issues):
    """The open steps whose issues are all closed. The review of the whole step closes them, so these still wait for it."""
    return [step for step in steps if is_planned(step, issues) and all(issue["state"] == "closed" for issue in in_step(step, issues))]


def between_steps(issues, steps):
    """What has to happen before the next step starts, or None. `issues` are all there are, `steps` only the open ones."""
    step = first([*steps, *(issue["milestone"] for issue in startable(issues))])
    if step in finished(steps, issues):
        return f'"{step["title"]}" is done. Start the workflow "Review the whole step".'
    early = [issue["number"] for each in steps if not is_planned(each, issues) for issue in in_step(each, issues)]
    unsorted = sorted(issue["number"] for issue in issues if issue["state"] == "open" and waits(issue) and is_ours(issue) and issue["number"] not in early)
    under_way = step and {issue["state"] for issue in in_step(step, issues) if not waits(issue)} == {"open", "closed"}
    if unsorted and not under_way:
        return f"sort {', '.join(f'#{number}' for number in unsorted)}. Give each a step, or close it. Remove its label `triage`, unless that step isn't planned yet."
    if step and not is_planned(step, issues):
        return f'plan "{step["title"]}". Its issues aren\'t filed yet.'
    return None


def quiet(updated, now, after=ABANDONED_AFTER):
    return now - datetime.fromisoformat(updated) > after


def stuck(pull, records, now, after=ABANDONED_AFTER):
    """What its agent should have done about a pull request nobody touched for that long, or None if it isn't the agent's turn."""
    if not quiet(pull["updated_at"], now, after):
        return None
    # A decision about an older version says nothing about this one.
    state = next((record["state"] for record in records[-1:] if record["commit"] == pull["head"]["sha"]), None)
    return {
        "pass": "it passed but never merged",
        "ask": None,  # Gus's turn. GitHub told Gus when it asked.
        "waiting": None,  # GitHub's turn. It's tried again by itself.
    }.get(state, "it isn't finished")


def read_issues(repository):
    """All issues, closed ones too. GitHub lists pull requests among them."""
    return [issue for issue in github.pages(f"repos/{repository}/issues?state=all") if "pull_request" not in issue]


def overview(repository):
    """The open pull requests with their records, all issues, what comes first and what is ready."""
    pulls = [
        (pull, read_records(github.pages(f"repos/{repository}/issues/{pull['number']}/comments")))
        for pull in github.pages(f"repos/{repository}/pulls?state=open")
        # A stranger's copy must not decide what agents work on.
        if (pull["head"]["repo"] or {}).get("full_name") == repository
    ]
    found = read_issues(repository)
    taken = {number for pull, _ in pulls for number in rules.mentions(pull["body"])}

    def is_blocked(number):
        blockers = github.pages(f"repos/{repository}/issues/{number}/dependencies/blocked_by")
        return any(blocker["state"] == "open" for blocker in blockers)

    due = between_steps(found, github.pages(f"repos/{repository}/milestones?state=open"))
    return pulls, found, due, [] if due else ready_issues(found, is_blocked, taken)


def failed_on_main(repository, issues):
    """Links to the failed test runs on main that no issue links to yet.

    Also those before a newer pass. Random tests try new numbers on every merge, and only there, so the next one can miss
    what this one found.
    """
    runs = github.get(f"repos/{repository}/actions/workflows/ci.yml/runs?branch=main&event=push&status=completed")["workflow_runs"]
    known = "\n".join(issue["body"] or "" for issue in issues if is_ours(issue))
    return [run["html_url"] for run in runs if run["conclusion"] not in ("success", "cancelled") and run["html_url"] not in known]


def main():
    repository = os.environ.get("REPOSITORY", "gusmcgee/mcp-proxy")
    now = datetime.now(timezone.utc)
    pulls, found, due, ready = overview(repository)
    for run in failed_on_main(repository, found):
        print(f"First: the tests failed on main. File an issue that links this run: {run}")
    for pull, records in pulls:
        need = stuck(pull, records, now)
        if need:
            print(f"First: pull request #{pull['number']}, {pull['title']}. Nobody has touched it for hours: {need}.")

    if due:
        print(f"First: {due}")
    elif ready:
        print("Ready:", *(f"#{issue['number']}, {issue['title']}" for issue in ready), sep="\n")
    else:
        print("No issue is ready. Every one is done, blocked, being worked on or still waiting to be sorted.")


if __name__ == "__main__":
    main()
