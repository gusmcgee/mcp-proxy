#!/usr/bin/env -S uv run --script
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

import run_tests

FOLDERS = ["backend", "test-servers"]
MUST_FAIL = re.compile(r"Must fail: (\w+)")


class ProvesNothing(Exception):
    pass


def copy(root, trial):
    for folder in FOLDERS:
        shutil.rmtree(trial / folder, ignore_errors=True)
        # Cargo only compares times, so with the files' old ones it would test the build before.
        shutil.copytree(
            root / folder,
            trial / folder,
            copy_function=shutil.copyfile,
            ignore=shutil.ignore_patterns("target", "node_modules"),
        )


def plant(patch, trial):
    # Inside another repository, `git apply` skips files without a word.
    alone = {**os.environ, "GIT_CEILING_DIRECTORIES": str(trial.parent)}
    done = subprocess.run(
        ["git", "apply", str(patch)], cwd=trial, env=alone, capture_output=True, text=True, check=False
    )
    if done.returncode:
        raise ProvesNothing(f"the patch doesn't apply, so bring it up to date\n{done.stderr}")


def test(names, trial):
    done = subprocess.run(
        [
            "cargo",
            "test",
            "--workspace",
            "--locked",
            "--no-fail-fast",
            "--tests",
            "--",
            "--test-threads=1",
            "--exact",
            *names,
        ],
        cwd=trial / "backend",
        check=False,
        env={**os.environ, "CARGO_TARGET_DIR": str(trial / "target"), "CARGO_PROFILE_DEV_DEBUG": "0"},
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )
    try:
        results = run_tests.parse(done.stdout, done.returncode)
    except run_tests.Unreadable as error:
        raise ProvesNothing(f"{error}\n{done.stdout}")
    return {name.split("::")[-1]: result for name, result in results.items()}, done.stdout


def main(root):
    root = Path(root).resolve()
    trial = root / "backend/target/planted-bugs"
    must_fail = {}
    for patch in sorted((root / "backend/planted-bugs").glob("*")):
        named = MUST_FAIL.fullmatch(patch.read_text().partition("\n")[0])
        if not named:
            return f'{patch.name}: the first line has to be "Must fail: " and the name of a test'
        must_fail[patch] = named[1]
    if not must_fail:
        return "there are no planted bugs"

    names = sorted(set(must_fail.values()))
    copy(root, trial)
    try:
        results, output = test(names, trial)
    except ProvesNothing as problem:
        return f"without a planted bug: {problem}"
    if broken := [name for name in names if results.get(name) != "ok"]:
        return f"{output}\n{', '.join(broken)} doesn't pass without a planted bug, so it would seem to notice every one"

    missed = []
    for patch, name in must_fail.items():
        start = time.monotonic()
        copy(root, trial)
        try:
            plant(patch, trial)
            results, output = test([name], trial)
            if results.get(name) != "FAILED":
                raise ProvesNothing(f"nothing noticed this bug, because {name} still passes")
        except ProvesNothing as problem:
            missed.append(patch.stem)
            print(f"{patch.stem}: {problem}", flush=True)
        else:
            print(f"{patch.stem}: noticed by {name}, {time.monotonic() - start:.0f}s", flush=True)
    if missed:
        return f"{len(missed)} of {len(must_fail)} planted bugs prove nothing: {', '.join(missed)}"
    print(f"all {len(must_fail)} planted bugs were noticed")


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:] or [Path(__file__).parents[2]]))
