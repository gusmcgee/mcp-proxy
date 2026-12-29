#!/usr/bin/env python3
"""Tell pull requests that have a conflict now. GitHub starts no tests then, so nobody else would.

Reads REPOSITORY, and after a pull request changed: PULL and RUN. Then it also takes back an earlier pass, because a new
description or target counts only after new tests and a new review.
"""
import os
import time

import github
from decide import BOT, set_status


def read_pull(repository, number):
    """The pull request, once GitHub knows whether it has a conflict. It works that out only when someone asks."""
    for _ in range(6):
        pull = github.get(f"repos/{repository}/pulls/{number}")
        if pull["state"] != "open" or pull["mergeable"] is not None:
            break
        time.sleep(3)
    return pull


def message(pull, comments):
    """What to say, once for each version, or None."""
    base, mark = pull["base"]["ref"], f"<!-- conflict {pull['head']['sha']} -->"
    if pull["mergeable"] is not False or any(comment["user"]["login"] == BOT and mark in comment["body"] for comment in comments):
        return None
    return f"**This has a conflict with `{base}`.** If you wrote this, merge `{base}` into this branch and push, even if it waits for Gus.\n\n{mark}"


def main():
    repository, changed = os.environ["REPOSITORY"], os.environ.get("PULL")
    if changed:
        pull = github.get(f"repos/{repository}/pulls/{changed}")
        set_status(repository, pull["head"]["sha"], pull["base"]["ref"], "running", os.environ["RUN"])
    for number in [changed] if changed else [pull["number"] for pull in github.pages(f"repos/{repository}/pulls?state=open")]:
        pull = read_pull(repository, number)
        if text := message(pull, github.pages(f"repos/{repository}/issues/{pull['number']}/comments")):
            github.comment(repository, pull["number"], text)


if __name__ == "__main__":
    main()
