#!/usr/bin/env python3
"""Pass a pull request that Gus approved. Its job only starts after Gus pressed the button.

Reads REPOSITORY, PULL, COMMIT, BASE and RUN.
"""
import os

import decide
import github


def main():
    repository, number, commit, base, run = (os.environ[name] for name in ("REPOSITORY", "PULL", "COMMIT", "BASE", "RUN"))
    if not decide.is_current(repository, number, commit, base):
        print("The pull request changed after the question, so the answer doesn't fit it any more.")
        return
    asked = decide.read_records(github.pages(f"repos/{repository}/issues/{number}/comments"))[-1]
    if asked["state"] != "ask" or asked["commit"] != commit:
        raise SystemExit("the last decision wasn't this question")
    text = f"**Approved by Gus** `{commit[:7]}`\n\n{decide.write_record({**asked, 'state': 'pass', 'open': []})}"
    github.call("POST", f"repos/{repository}/issues/{number}/comments", {"body": text})
    decide.set_status(repository, commit, base, "pass", run)


if __name__ == "__main__":
    main()
