#!/usr/bin/env -S uv run --script
import os
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path


class Unreadable(Exception):
    pass


PROGRAM = re.compile(r"^\s+(?:Running (?:unittests )?|Doc-tests )(\S+)")
ANNOUNCED = re.compile(r"^running (\d+) tests?$")
RESULT = re.compile(r"^test (.+?)(?: - should panic)? \.\.\. (ok|FAILED|ignored)\b")
FAILED_PROGRAMS = re.compile(r"^error: (\d+) targets? failed:")
WRITTEN = re.compile(
    r"^\s*#\[(?:\w+::)*test\b[^\]]*\](?:\s*#\[[^\]]*\])*\s*(?:pub\s+)?(?:async\s+)?fn\s+(\w+)", re.MULTILINE
)


def parse(output, exit_code) -> dict[str, str]:
    results = {}
    failed_programs = set()
    program, path = None, ""
    expected = seen = cargo_says = 0
    finished = True

    def close():
        if not finished:
            raise Unreadable(f"{program} stopped before reporting its result")

    for line in output.splitlines():
        if "could not compile" in line:
            raise Unreadable("the code doesn't compile")
        if match := PROGRAM.match(line):
            close()
            path = match[1]
            program = Path(path).stem if path.startswith("tests/") else path
            expected, seen, finished = 0, 0, False
        elif match := ANNOUNCED.match(line):
            expected += int(match[1])
            finished = False
        elif match := RESULT.match(line):
            says_its_file = path.startswith("tests/") and "::" in match[1]
            name = match[1] if says_its_file else f"{program}::{match[1]}"
            if name in results:
                raise Unreadable(f"two tests are called {name}")
            results[name] = match[2]
            seen += 1
            if match[2] == "FAILED":
                failed_programs.add(program)
        elif line.startswith("test result:"):
            if seen != expected:
                raise Unreadable(f"{program} announced {expected} tests but {seen} reported")
            finished = True
        elif match := FAILED_PROGRAMS.match(line):
            cargo_says = int(match[1])
    close()
    if cargo_says != len(failed_programs) or bool(exit_code) != bool(cargo_says):
        raise Unreadable("cargo and the test results disagree about what failed")
    return results


def never_ran(project, results):
    ran = Counter(name.split("::")[-1] for name in results)
    problems = []
    for file in sorted(Path(project).rglob("*.rs")):
        path = file.relative_to(project)
        if "target" in path.parts:
            continue
        for name in WRITTEN.findall(file.read_text()):
            ran[name] -= 1
            if ran[name] < 0:
                problems.append(f"{name} is written in {path} but never ran")
    return problems


def judge(results, not_built):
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


def cargo_test(project):
    more_than_processors_because_tests_often_wait = 2 * (os.cpu_count() or 1)
    done = subprocess.run(
        [
            "cargo",
            "test",
            "--workspace",
            "--locked",
            "--no-fail-fast",
            "--",
            f"--test-threads={more_than_processors_because_tests_often_wait}",
        ],
        cwd=project,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        check=False,
    )
    return done.stdout, done.returncode


def main(project, list_file):
    output, exit_code = cargo_test(project)
    print(output)
    try:
        results = parse(output, exit_code)
    except Unreadable as error:
        return f"can't trust this run: {error}"
    not_built = read_list(Path(list_file).read_text())
    problems = judge(results, not_built) + never_ran(project, results)
    if problems:
        return "\n".join(problems)
    print(f"{len(results) - len(not_built)} tests passed, {len(not_built)} not built yet")


if __name__ == "__main__":
    sys.exit(main(*sys.argv[1:]))
