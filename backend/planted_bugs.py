#!/usr/bin/env -S uv run --script
"""Plant each bug in planted-bugs/ in a copy of the code, and make sure that its test notices.

Usage: planted_bugs.py [TOP_FOLDER]

To add a bug, change the code, save `git diff` as a new patch file, put "Must fail: " and the test's name on a line above
it, and undo the change.
"""
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "pipeline"))
import run_tests

FOLDERS = ["backend", "test-servers"]
MUST_FAIL = re.compile(r"Must fail: (\w+)")


class Problem(Exception):
    """Why a planted bug proves nothing. It may come with what cargo printed."""


def copy(root, trial):
    """Put a fresh copy of the code in `trial`, so a bug that stays behind is never in the real files."""
    for folder in FOLDERS:
        shutil.rmtree(trial / folder, ignore_errors=True)
        # Cargo goes by time. With the files' old times it would test the build with the bug before.
        shutil.copytree(
            root / folder, trial / folder, copy_function=shutil.copyfile,
            ignore=shutil.ignore_patterns("target", "node_modules"),
        )


def plant(patch, trial):
    # The copy is inside a repository, where git would skip these files without a word.
    alone = {**os.environ, "GIT_CEILING_DIRECTORIES": str(trial.parent)}
    done = subprocess.run(["git", "apply", str(patch)], cwd=trial, env=alone, capture_output=True, text=True)
    if done.returncode:
        raise Problem(f"the patch doesn't apply, so bring it up to date\n{done.stderr}")


def test(names, trial):
    """Run only the tests with these names. Return {name: "ok", "FAILED" or "ignored"} and what cargo printed."""
    done = subprocess.run(
        # One at a time, so each runs the same way without a planted bug as with one.
        ["cargo", "test", "--workspace", "--locked", "--no-fail-fast", "--tests", "--", "--test-threads=1", "--exact", *names],
        cwd=trial / "backend",
        # Nobody debugs these builds, and without that they take less time and space.
        env={**os.environ, "CARGO_TARGET_DIR": str(trial / "target"), "CARGO_PROFILE_DEV_DEBUG": "0"},
        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    try:
        results = run_tests.parse(done.stdout, done.returncode)
    except run_tests.Unreadable as error:
        raise Problem(f"{error}\n{done.stdout}")
    return {name.split("::")[-1]: result for name, result in results.items()}, done.stdout


def main(root):
    root = Path(root).resolve()
    trial = root / "backend/target/planted-bugs"
    must_fail = {}
    for patch in sorted((root / "backend/planted-bugs").glob("*.patch")):
        named = MUST_FAIL.fullmatch(patch.read_text().partition("\n")[0])
        if not named:
            return f'{patch.name}: the first line has to be "Must fail: " and the name of a test'
        must_fail[patch] = named[1]
    if not must_fail:
        return "there are no planted bugs"

    # A test that fails anyway, such as without Docker, would seem to notice every bug.
    names = sorted(set(must_fail.values()))
    copy(root, trial)
    try:
        results, output = test(names, trial)
    except Problem as problem:
        return f"without a planted bug: {problem}"
    if broken := [name for name in names if results.get(name) != "ok"]:
        return f"{output}\n{', '.join(broken)} doesn't pass without a planted bug"

    missed = []
    for patch, name in must_fail.items():
        start = time.monotonic()
        copy(root, trial)
        try:
            plant(patch, trial)
            results, output = test([name], trial)
            if results.get(name) != "FAILED":
                raise Problem(f"nothing noticed this bug, because {name} still passes")
        except Problem as problem:
            missed.append(patch.stem)
            print(f"{patch.stem}: {problem}", flush=True)
        else:
            print(f"{patch.stem}: noticed by {name}, {time.monotonic() - start:.0f}s", flush=True)
    if missed:
        return f"{len(missed)} of {len(must_fail)} planted bugs prove nothing: {', '.join(missed)}"
    print(f"all {len(must_fail)} planted bugs were noticed")


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:] or [Path(__file__).parent.parent]))
