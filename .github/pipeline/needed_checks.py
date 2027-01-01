#!/usr/bin/env -S uv run --script
import json
import shlex
import sys
from pathlib import Path

import github
import rules

ROOT = Path(__file__).resolve().parents[2]


def changed_paths(repo, before):
    return [path for path in rules.git(repo, "diff", "--name-only", "--no-renames", "-z", before).split("\0") if path]


def needed(checks, config, paths):
    if not all(rules.matches(path, config["parts"] + config["docs"]) for path in paths):
        return checks
    return [
        check
        for check in checks
        if "only_for" not in check or any(rules.matches(path, check["only_for"]) for path in paths)
    ]


def jobs(checks):
    names: dict[str, list[str]] = {}
    for check in checks:
        names.setdefault(check["job"], []).append(check["name"])
    return [{"name": job, "checks": shlex.join(checks)} for job, checks in names.items()]


def jobs_on_other_machines(checks):
    return [
        {"name": f"{check['job']} on {machine}", "checks": shlex.join([check["name"]]), "machine": machine}
        for check in checks
        if (machine := check.get("by_hand_also_on"))
    ]


def main(before=None):
    config = json.loads((ROOT / ".github/pipeline/config.json").read_text())
    checks = json.loads((ROOT / config["checks"]).read_text())
    chosen = needed(checks, config, changed_paths(ROOT, before)) if before else checks
    print("\n".join(f"{'runs ' if check in chosen else 'not needed '} {check['name']}" for check in checks))
    github.output("jobs", jobs(chosen) + ([] if before else jobs_on_other_machines(chosen)))


if __name__ == "__main__":
    main(*sys.argv[1:])
