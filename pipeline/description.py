#!/usr/bin/env python3
"""Tidy up after a new pull request. Reads REPOSITORY.

- Take the "Requested by" line out of every open description. Claude's project threads are told to put it there, no
  setting turns it off, and its link only opens for Gus.
- Take the mark that `issues.py --take` set off the issue. The pull request itself now says that someone works on it.
"""
import os
import re

import github
import rules
from issues import TAKEN

LINE = re.compile(
    r"^_Requested by \*\*[^*\r\n]+\*\* · \[project thread\]\(https://claude\.ai/[^)\s]+\)_[ \t]*(?:\r?\n|\Z)", re.MULTILINE
)


def clean(text):
    return LINE.sub("", text)


def main():
    repository = os.environ["REPOSITORY"]
    pulls = github.pages(f"repos/{repository}/pulls?state=open")
    for pull in pulls:
        before = pull["body"] or ""
        after = clean(before)
        if after != before:
            github.call("PATCH", f"repos/{repository}/pulls/{pull['number']}", {"body": after}, repeat=True)
            print(f"Cleaned the description of pull request {pull['number']}.")
    ours = [pull for pull in pulls if (pull["head"]["repo"] or {}).get("full_name") == repository]
    named = {number for pull in ours for number in rules.mentions(pull["body"])}
    for issue in github.pages(f"repos/{repository}/issues?state=open&labels={TAKEN}"):
        if issue["number"] in named:
            github.call("DELETE", f"repos/{repository}/issues/{issue['number']}/labels/{TAKEN}")


if __name__ == "__main__":
    main()
