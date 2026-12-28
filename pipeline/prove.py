#!/usr/bin/env python3
"""Check whether each finding is real, by running its test.

Usage: prove.py CHECKOUT BEFORE COMMIT
CHECKOUT holds the changed code, BEFORE the code it grew from. Reads gate.json and review-*.json, writes proofs.json.
This runs the change's code and the reviewers' tests, so its job holds no token and can't write.
If a test can't be run at all, this fails, because a finding nobody checked must not count as wrong.
"""
import json
import os
import re
import signal
import subprocess
import sys
from contextlib import nullcontext
from pathlib import Path

import github
import rules
import running_app

HERE = Path(__file__).resolve().parent
FILE = "pipeline_finding"
BUILD_SECONDS, TEST_SECONDS = 900, 300  # The first test that needs Postgres downloads it too.
BROWSER_OUTCOMES = {3: "fails", 0: "passes", 1: "broken"}


class NoResult(Exception):
    """The test never got to run, so it says nothing about the finding."""


def run(command, folder, seconds):
    """Return (exit code, or None if it was stopped for taking too long, what was printed)."""
    process = subprocess.Popen(command, cwd=folder, text=True, errors="replace", start_new_session=True,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    try:
        output = process.communicate(timeout=seconds)[0]
        return process.returncode, output
    except subprocess.TimeoutExpired:
        # The test runs in a program that cargo started, so both have to go.
        os.killpg(process.pid, signal.SIGKILL)
        return None, process.communicate()[0] + f"\nStill running after {seconds} seconds."


def rust_test(repo, config, finding):
    """Return ("fails", "passes" or "broken", what was printed). "broken" means the test itself is no good."""
    test = finding["test"]
    if not re.fullmatch(r"\w+", test["name"]):
        return "broken", "The test's name isn't a name."
    project = next((p for p in config["projects"] if finding["file"].startswith(p["folder"] + "/")), config["projects"][0])
    folder = Path(repo, project["folder"])
    file = Path(repo, project["tests"], f"{FILE}.rs")
    file.parent.mkdir(exist_ok=True)
    file.write_text(test["code"])
    command = ["cargo", "test", "--locked", "--test", FILE]
    try:
        built, output = run([*command, "--no-run"], folder, BUILD_SECONDS)
        if built != 0:
            if "could not compile" in output:
                return "broken", output
            raise NoResult(output)
        outcomes = []
        for _ in range(2):
            ended, output = run([*command, "--", "--nocapture", test["name"]], folder, TEST_SECONDS)
            outcomes.append(read_outcome(ended, output))
            if outcomes[-1] != "passes":
                return outcomes[-1], output
        return "passes", output
    finally:
        file.unlink()


def read_outcome(ended, output):
    if "running 1 test\n" not in output:
        return "broken"
    # A crash or an endless loop leaves no result line, and is as much a failure as any.
    return "passes" if ended == 0 and re.search(r"^test result: ok\. 1 passed", output, re.M) else "fails"


def browser_test(config, finding):
    try:
        done = subprocess.run(
            ["docker", "run", "-i", "--rm", "--network", running_app.NETWORK, "-v", f"{HERE}/browser_check.js:/app/check.js:ro",
             "--entrypoint", "node", config["browser"], "/app/check.js"],
            input=finding["test"]["code"], text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120,
        )
    except subprocess.TimeoutExpired:
        return "broken", "It took too long."
    if done.returncode not in BROWSER_OUTCOMES:
        raise NoResult(done.stdout)
    return BROWSER_OUTCOMES[done.returncode], done.stdout


def quoted(finding, added, rule_text):
    """Whether the finding quotes a line the change added and a rule that is written down."""
    def even(text):
        return " ".join(text.split())

    # Reviewers read a diff, so they sometimes copy its mark along.
    line, rule = even(finding["line_text"].strip().removeprefix("+")), even(finding["rule"])
    lines = [even(each) for each in added.get(finding["file"], [])]
    return bool(line) and line in lines and len(rule) >= 15 and rule in even(rule_text)


def prove(finding, run_test, is_quoted):
    """`run_test(finding, before)` returns (outcome, output). `ask` says whether a second reviewer has to look."""
    result = {"outcome": None, "how": None, "output": "", "before": None}
    if finding["test"]["kind"] == "none":
        return {**result, "how": "quote" if is_quoted(finding) else None, "ask": True}
    result["outcome"], result["output"] = run_test(finding, False)
    if result["outcome"] == "fails":
        result |= {"how": "test", "before": run_test(finding, True)[0]}
    # Only a test that ran and passed settles a finding. A mistake in a test says nothing about the problem.
    return {**result, "ask": result["outcome"] != "passes"}


def edited_tests(edits, old_tests):
    """One question about every test that a script saw change, because it can't tell a weaker one from a renamed one."""
    if not edits and not old_tests:
        return []
    return [{"title": "A test checks less than before", "why": "\n".join(["A script noticed:", *edits, *old_tests]), "file": "", "line_text": "",
             "rule": "", "test": {"kind": "none", "name": "", "code": ""}, "reviewer": "script"}]


def main(repo, before, commit):
    config = json.loads((HERE / "config.json").read_text())
    gate = json.loads(Path("gate.json").read_text())
    start = gate["start"]
    added = {f.path: f.added for f in rules.load(repo, start, commit, config, "", {}).files}
    # The rules as they stand on main. A change can't write the rule it is judged by.
    rule_text = "\n".join(Path(HERE.parent, path).read_text() for path in [*config["design"], "CLAUDE.md"])

    findings = [{**finding, "reviewer": "earlier"} for finding in gate["open"]]
    for name in gate["verdict"]["reviewers"]:
        findings += [{**finding, "reviewer": name} for finding in json.loads(Path(f"review-{name}.json").read_text())["findings"]]

    old_tests = Path("old-tests.json")  # Missing if that job failed, and then nothing passes anyway.
    findings += edited_tests(gate["verdict"]["tests"], json.loads(old_tests.read_text())["reasons"] if old_tests.exists() else [])

    def run_test(finding, old):
        if finding["test"]["kind"] == "rust":
            return rust_test(before if old else repo, config, finding)
        # Starting the old app as well would take minutes, and tells the second reviewer little.
        return ("unknown", "") if old else browser_test(config, finding)

    needs_app = any(finding["test"]["kind"] == "browser" for finding in findings)
    names = rules.test_names(repo, commit, config)
    app_log, proofs = None, []
    try:
        with running_app.running(repo, config) if needs_app else nullcontext():
            for finding in findings:
                proof = {"finding": finding, **prove(finding, run_test, lambda each: quoted(each, added, rule_text))}
                proof["output"] = proof["output"][-3000:]
                # It's fixed, but nothing would notice if it came back.
                proof["missing"] = finding["reviewer"] == "earlier" and proof["outcome"] == "passes" \
                    and finding["test"]["kind"] == "rust" and finding["test"]["name"] not in names
                proofs.append(proof)
    except running_app.AppFailed as error:
        app_log = str(error)
    print(json.dumps(proofs, indent=2), app_log or "")
    Path("proofs.json").write_text(json.dumps({"commit": commit, "app": app_log, "proofs": proofs}))
    github.output("confirm", "yes" if any(proof["ask"] for proof in proofs) else "no")


if __name__ == "__main__":
    main(*sys.argv[1:])
