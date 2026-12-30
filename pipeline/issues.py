#!/usr/bin/env -S uv run --script
"""List the issues that can be started now. The project's coordinator picks one, because it knows what else is going on."""
import os
from datetime import datetime, timedelta, timezone

import github
import rules
from decide import BOT

ABANDONED_AFTER = timedelta(hours=6)  # A thread can also be silent because it waits for the plan's five-hour limit.


def has_label(issue, name):
    return any(label["name"] == name for label in issue["labels"])


def is_ours(issue):
    """A stranger's issue must not decide what agents work on, because its text could give orders."""
    return issue["user"]["login"] == BOT or issue["author_association"] in ("OWNER", "MEMBER", "COLLABORATOR")


def waits(issue):
    """It waits for the coordinator to sort it, or for its milestone's plan."""
    return has_label(issue, "triage")


def in_milestone(milestone, issues):
    return [issue for issue in issues if issue["milestone"] and issue["milestone"]["number"] == milestone["number"]]


def startable(issues):
    return [issue for issue in issues if issue["state"] == "open" and issue["milestone"] and not waits(issue)]


def first(milestones):
    return min(milestones, key=lambda milestone: milestone["number"], default=None)


def ready_issues(issues, is_blocked, taken):
    """The issues of the current milestone that are sorted, not blocked and not being worked on."""
    found = startable(issues)
    milestone = first(issue["milestone"] for issue in found)
    return [
        issue for issue in sorted(found, key=lambda issue: issue["number"])
        if issue["milestone"]["number"] == milestone["number"] and issue["number"] not in taken and not is_blocked(issue["number"])
    ]


def is_planned(milestone, issues):
    """An issue filed before its milestone was planned keeps `triage` until then, even if it gets closed."""
    return not all(map(waits, in_milestone(milestone, issues)))


def finished(milestones, issues):
    """The open milestones whose issues are all closed. The review of the whole app closes them, so these still wait for it."""
    return [milestone for milestone in milestones if is_planned(milestone, issues) and all(issue["state"] == "closed" for issue in in_milestone(milestone, issues))]


def unreleased(closed, releases):
    newest = max(closed, key=lambda milestone: milestone["closed_at"], default=None)
    last_release = max((release["published_at"] for release in releases if not release["draft"]), default="")
    return newest if newest and newest["closed_at"] > last_release else None


def between_milestones(issues, milestones, to_release=None):
    """What has to happen before the next milestone starts, or None. `issues` are all there are, `milestones` only the open ones."""
    milestone = first([*milestones, *(issue["milestone"] for issue in startable(issues))])
    if milestone in finished(milestones, issues):
        return f'"{milestone["title"]}" is done. Start the workflow "Review the whole app".'
    early = [issue["number"] for each in milestones if not is_planned(each, issues) for issue in in_milestone(each, issues)]
    unsorted = sorted(issue["number"] for issue in issues if issue["state"] == "open" and waits(issue) and is_ours(issue) and issue["number"] not in early)
    under_way = milestone and {issue["state"] for issue in in_milestone(milestone, issues) if not waits(issue)} == {"open", "closed"}
    if unsorted and (to_release or not under_way):
        return f"sort {', '.join(f'#{number}' for number in unsorted)}. Give each a milestone, or close it. Remove its label `triage`, unless that milestone isn't planned yet."
    if to_release and not startable(in_milestone(to_release, issues)):
        return f'release "{to_release["title"]}". pipeline/README.md says how.'
    if milestone and not is_planned(milestone, issues):
        return f'plan "{milestone["title"]}". Its issues aren\'t filed yet.'
    return None


def quiet(updated, now):
    return now - datetime.fromisoformat(updated) > ABANDONED_AFTER


def stuck(pull, statuses):
    """What its agent should have done about a pull request nobody touched for hours, or None if it isn't the agent's turn."""
    decision = next((status["description"] for status in statuses if status["context"] == f"ready for {pull['base']['ref']}"), None)
    return {
        "Passed": "it passed but never merged, so it may have a conflict",
        "Waits for the maintainer": None,
    }.get(decision, "it isn't finished")


def read_issues(repository):
    """All issues, closed ones too. GitHub lists pull requests among them."""
    return [issue for issue in github.pages(f"repos/{repository}/issues?state=all") if "pull_request" not in issue]


def overview(repository):
    """The open pull requests, all issues, what comes first and what is ready."""
    pulls = [
        pull for pull in github.pages(f"repos/{repository}/pulls?state=open")
        # A stranger's copy must not decide what agents work on.
        if (pull["head"]["repo"] or {}).get("full_name") == repository
    ]
    found = read_issues(repository)
    taken = {number for pull in pulls for number in rules.mentions(f"{pull['title']}\n{pull['body']}")}

    def is_blocked(number):
        blockers = github.pages(f"repos/{repository}/issues/{number}/dependencies/blocked_by")
        return any(blocker["state"] == "open" for blocker in blockers)

    milestones = {state: github.pages(f"repos/{repository}/milestones?state={state}") for state in ("open", "closed")}
    due = between_milestones(found, milestones["open"], unreleased(milestones["closed"], github.pages(f"repos/{repository}/releases")))
    return pulls, found, due, [] if due else ready_issues(found, is_blocked, taken)


def failed_after_merging(repository, issues):
    """Links to the failed test runs on the default branch that no issue links to yet.

    Also those before a newer pass. Random tests try new numbers on every merge, and only there, so the next one can miss
    what this one found.
    """
    default = github.get(f"repos/{repository}")["default_branch"]
    runs = github.get(f"repos/{repository}/actions/workflows/ci.yml/runs?branch={default}&event=push&status=completed")["workflow_runs"]
    known = "\n".join(issue["body"] or "" for issue in issues if is_ours(issue))
    return [run["html_url"] for run in runs if run["conclusion"] not in ("success", "cancelled") and run["html_url"] not in known]


def main():
    repository = os.environ.get("REPOSITORY", "gusmcgee/mcp-proxy")
    now = datetime.now(timezone.utc)
    pulls, found, due, ready = overview(repository)
    for run in failed_after_merging(repository, found):
        print(f"First: the tests failed after a merge. File an issue that links this run: {run}")
    for pull in pulls:
        if not quiet(pull["updated_at"], now):
            continue
        if need := stuck(pull, github.get(f"repos/{repository}/commits/{pull['head']['sha']}/status")["statuses"]):
            print(f"First: pull request #{pull['number']}, {pull['title']}. Nobody has touched it for hours: {need}.")

    if due:
        print(f"First: {due}")
    elif ready:
        print("Ready:", *(f"#{issue['number']}, {issue['title']}" for issue in ready), sep="\n")
    else:
        print("No issue is ready. Every one is done, blocked, being worked on or still waiting to be sorted.")


if __name__ == "__main__":
    main()
