#!/usr/bin/env python3
"""Run a Rust project's tests and judge them against its not-built-yet list.

Usage: run_tests.py PROJECT_DIR LIST_FILE

Tests on the list are approved examples whose code doesn't exist yet. They must
fail. Every other test must pass, and none may be switched off.
"""
import re
import subprocess
import sys
from pathlib import Path


class Unreadable(Exception):
    """The output can't be trusted to hold every result."""


PROGRAM = re.compile(r"^\s+Running (?:unittests )?(\S+) \(")
DOC_TESTS = re.compile(r"^\s+Doc-tests (\S+)")
ANNOUNCED = re.compile(r"^running (\d+) tests?$")
RESULT = re.compile(r"^test (.+?)(?: - should panic)? \.\.\. (ok|FAILED|ignored)\b")


def parse(output):
    """Return {"file::test": "ok" | "FAILED" | "ignored"}."""
    results = {}
    program = None
    expected = seen = 0
    finished = True

    def close():
        if not finished:
            raise Unreadable(f"{program} stopped before reporting its result")

    for line in output.splitlines():
        if "could not compile" in line:
            raise Unreadable("the code doesn't compile")
        if match := PROGRAM.match(line) or DOC_TESTS.match(line):
            close()
            path = match[1]
            program = Path(path).stem if path.startswith("tests/") else path
            expected, seen, finished = 0, 0, False
        elif match := ANNOUNCED.match(line):
            expected = int(match[1])
        elif match := RESULT.match(line):
            results[f"{program}::{match[1]}"] = match[2]
            seen += 1
        elif line.startswith("test result:"):
            if seen != expected:
                raise Unreadable(f"{program} announced {expected} tests but reported {seen}")
            finished = True
    close()
    return results


def judge(results, not_built):
    """Return what's wrong, one line each."""
    if not results:
        return ["no tests ran"]
    problems = []
    for name, result in results.items():
        if result == "ignored":
            problems.append(f"{name} is switched off")
        elif result == "FAILED" and name not in not_built:
            problems.append(f"{name} failed")
        elif result == "ok" and name in not_built:
            problems.append(f"{name} passes now, so take it off the not-built-yet list")
    for name in not_built:
        if name not in results:
            problems.append(f"{name} is on the not-built-yet list but doesn't exist")
    return problems


def read_list(text):
    names = (line.split("#")[0].strip() for line in text.splitlines())
    return [name for name in names if name]


def main(project, list_file):
    done = subprocess.run(
        ["cargo", "test", "--locked", "--no-fail-fast"],
        cwd=project, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    print(done.stdout)
    try:
        results = parse(done.stdout)
    except Unreadable as error:
        return f"can't trust this run: {error}"
    not_built = read_list(Path(list_file).read_text())
    problems = judge(results, not_built)
    if problems:
        return "\n".join(problems)
    if done.returncode and "FAILED" not in results.values():
        return "cargo reported a failure that no test explains"
    print(f"{len(results) - len(not_built)} tests passed, {len(not_built)} not built yet")


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
