#!/usr/bin/env -S uv run --script
"""Take the "Requested by" line out of every open pull request's description. Reads REPOSITORY.

Claude's project threads are told to put it there, no setting turns it off, and its link only opens for the maintainer.
"""
import os
import re

import github

LINE = re.compile(
    r"^_Requested by \*\*[^*\r\n]+\*\* · \[project thread\]\(https://claude\.ai/[^)\s]+\)_[ \t]*(?:\r?\n|\Z)", re.MULTILINE
)


def clean(text):
    return LINE.sub("", text)


def main():
    repository = os.environ["REPOSITORY"]
    for pull in github.pages(f"repos/{repository}/pulls?state=open"):
        before = pull["body"] or ""
        after = clean(before)
        if after != before:
            github.call("PATCH", f"repos/{repository}/pulls/{pull['number']}", {"body": after}, repeat=True)
            print(f"Cleaned the description of pull request {pull['number']}.")


if __name__ == "__main__":
    main()
