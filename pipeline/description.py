#!/usr/bin/env python3
"""Take the "Requested by" line out of every open pull request's description.

Claude's project threads are told to put it there and no setting turns it off. Its link only opens for Gus, so
it says nothing to anyone else. Everything else in a description stays as it is. Reads REPOSITORY.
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
