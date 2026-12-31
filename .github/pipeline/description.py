#!/usr/bin/env -S uv run --script
import hashlib
import os
import re

import github

LINE_OF_CLAUDES_PROJECT_THREADS = re.compile(
    r"^_Requested by \*\*[^*\r\n]+\*\* · \[project thread\]\(https://claude\.ai/[^)\s]+\)_[ \t]*(?:\r?\n|\Z)",
    re.MULTILINE,
)


def clean(text):
    return LINE_OF_CLAUDES_PROJECT_THREADS.sub("", text)


def with_title(pull):
    return f"{pull['title']}\n\n{clean(pull['body'] or '')}"


def fingerprint_without_spacing(text):
    return hashlib.sha256(" ".join(text.split()).encode(errors="replace")).hexdigest()


def main():
    repository = os.environ["REPOSITORY"]
    for pull in github.pages(f"repos/{repository}/pulls?state=open"):
        before = pull["body"] or ""
        after = clean(before)
        if after != before:
            github.call("PATCH", f"repos/{repository}/pulls/{pull['number']}", {"body": after}, safe_to_repeat=True)
            print(f"Cleaned the description of pull request {pull['number']}.")


if __name__ == "__main__":
    main()
