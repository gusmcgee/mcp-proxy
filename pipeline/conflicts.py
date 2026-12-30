#!/usr/bin/env -S uv run --script
"""Tell every open pull request that has a conflict now. GitHub starts no tests then, so nobody else would.

Reads REPOSITORY.
"""
import os
import time

import github
from decide import BOT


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
    return f"**This has a conflict with `{base}`.** If you wrote this, merge `{base}` into this branch and push, even if it waits for the maintainer.\n\n{mark}"


def main():
    repository = os.environ["REPOSITORY"]
    for listed in github.pages(f"repos/{repository}/pulls?state=open"):
        pull = read_pull(repository, listed["number"])
        if text := message(pull, github.pages(f"repos/{repository}/issues/{pull['number']}/comments")):
            github.comment(repository, pull["number"], text)


if __name__ == "__main__":
    main()
