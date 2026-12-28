#!/usr/bin/env python3
"""Run the tests from before a change against the changed code.

If a change edits a test and breaks what it used to check, only the old copy notices.

Usage: old_tests.py CHECKOUT START COMMIT
CHECKOUT holds the changed code, START is the commit it grew from. Writes old-tests.json.
This runs the change's code, so its job holds no token and can't write.
"""
import json
import shutil
import sys
from pathlib import Path

from rules import git
from run_tests import Unreadable, cargo_test, parse, read_list


def run(repo, start, config):
    reasons = []
    for project in config["projects"]:
        changed = git(repo, "diff", "--name-only", "--diff-filter=MDRT", "--no-renames", start, "HEAD", "--", project["tests"])
        if not changed:
            continue
        shutil.rmtree(Path(repo, project["tests"]), ignore_errors=True)
        git(repo, "checkout", start, "--", project["tests"])
        output, exit_code = cargo_test(Path(repo, project["folder"]))
        print(output)
        if "could not compile" in output:
            reasons.append("Tests from before this change don't build with it.")
            continue
        listed = read_list(git(repo, "show", f"{start}:{config['not_built_yet']}"))
        failed = [name for name, result in parse(output, exit_code).items() if result == "FAILED" and name not in listed]
        if failed:
            reasons.append(f"Tests from before this change fail on it: {', '.join(sorted(failed))}")
    return reasons


def main(repo, start, commit):
    config = json.loads(Path(__file__).with_name("config.json").read_text())
    try:
        reasons = run(repo, start, config)
    except Unreadable as error:
        reasons = [f"Tests from before this change couldn't be read: {error}"]
    Path("old-tests.json").write_text(json.dumps({"commit": commit, "reasons": reasons}))
    print(reasons)


if __name__ == "__main__":
    main(*sys.argv[1:])
