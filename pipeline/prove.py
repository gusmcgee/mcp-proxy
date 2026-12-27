#!/usr/bin/env python3
"""Check whether each finding is real, by running its test.

Usage: prove.py CHECKOUT BEFORE COMMIT
CHECKOUT holds the changed code, BEFORE the code it grew from. Reads gate.json and review-*.json, writes proofs.json.
This runs the change's code and the reviewers' tests, so its job holds no token and can't write.
"""
import json
import re
import subprocess
import sys
from contextlib import nullcontext
from pathlib import Path

import github
import rules
import running_app
from run_tests import Unreadable, parse

HERE = Path(__file__).resolve().parent
FILE = "pipeline_finding"


def rust_test(repo, config, finding):
    """Return ("fails", "passes" or "broken", what was printed)."""
    test = finding["test"]
    if not re.fullmatch(r"\w+", test["name"]):
        return "broken", "The test's name isn't a name."
    project = next((p for p in config["projects"] if finding["file"].startswith(p["folder"] + "/")), config["projects"][0])
    file = Path(repo, project["tests"], f"{FILE}.rs")
    file.parent.mkdir(exist_ok=True)
    file.write_text(test["code"])
    try:
        outcomes, output = set(), ""
        for _ in range(2):
            done = subprocess.run(
                ["cargo", "test", "--locked", "--test", FILE], timeout=600,
                cwd=Path(repo, project["folder"]), text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            output = done.stdout
            try:
                results = {name.split("::")[-1]: result for name, result in parse(output, done.returncode, all_programs=False).items()}
            except Unreadable as error:
                return "broken", f"{error}\n{output}"
            outcomes.add(results.get(test["name"]))
        if len(outcomes) > 1:
            return "broken", f"It doesn't end the same way twice.\n{output}"
        return {"FAILED": "fails", "ok": "passes"}.get(outcomes.pop(), "broken"), output
    except subprocess.TimeoutExpired:
        return "broken", "It took too long."
    finally:
        file.unlink()


def browser_test(config, finding):
    done = subprocess.run(
        ["docker", "run", "-i", "--rm", "--network", running_app.NETWORK, "-v", f"{HERE}/browser_check.js:/app/check.js:ro",
         "--entrypoint", "node", config["browser"], "/app/check.js"],
        input=finding["test"]["code"], text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=120,
    )
    return {3: "fails", 0: "passes"}.get(done.returncode, "broken"), done.stdout


def quoted(finding, added, rule_text):
    """Whether the finding quotes a line the change added and a rule that is written down."""
    def even(text):
        return " ".join(text.split())

    line, rule = even(finding["line_text"]), even(finding["rule"])
    lines = [even(each) for each in added.get(finding["file"], [])]
    return bool(line) and line in lines and len(rule) >= 15 and rule in even(rule_text)


def prove(finding, run_test, is_quoted):
    """`run_test(finding, before)` returns (outcome, output)."""
    result = {"proven": False, "how": None, "output": "", "before": None}
    if finding["test"]["kind"] == "none":
        if is_quoted(finding):
            result |= {"proven": True, "how": "quote"}
        return result
    outcome, result["output"] = run_test(finding, False)
    if outcome == "fails":
        result |= {"proven": True, "how": "test", "before": run_test(finding, True)[0]}
    return result


def main(repo, before, commit):
    config = json.loads((HERE / "config.json").read_text())
    gate = json.loads(Path("gate.json").read_text())
    start = gate["start"]
    added = {f.path: f.added for f in rules.load(repo, start, commit, config, "", {}).files}
    # The rules as they stand on main. A change can't write the rule it is judged by.
    rule_text = "\n".join(Path(HERE.parent, path).read_text() for path in [*config["design"], "CLAUDE.md"])

    findings = [{**finding, "reviewer": "earlier"} for finding in gate["open"]]
    for name in gate["verdict"]["reviewers"]:
        file = Path(f"review-{name}.json")
        if file.exists():
            findings += [{**finding, "reviewer": name} for finding in json.loads(file.read_text())["findings"]]

    def run_test(finding, old):
        if finding["test"]["kind"] == "rust":
            return rust_test(before if old else repo, config, finding)
        # Starting the old app as well would take minutes, and tells the second reviewer little.
        return ("unknown", "") if old else browser_test(config, finding)

    needs_app = any(finding["test"]["kind"] == "browser" for finding in findings)
    with running_app.running(repo, config) if needs_app else nullcontext():
        proofs = [
            {"finding": finding, **prove(finding, run_test, lambda each: quoted(each, added, rule_text))}
            for finding in findings
        ]
    for proof in proofs:
        proof["output"] = proof["output"][-3000:]
        print(json.dumps(proof, indent=2))
    Path("proofs.json").write_text(json.dumps({"commit": commit, "proofs": proofs}))
    new = [proof for proof in proofs if proof["proven"] and proof["finding"]["reviewer"] != "earlier"]
    github.output("confirm", "yes" if new else "no")


if __name__ == "__main__":
    main(*sys.argv[1:])
