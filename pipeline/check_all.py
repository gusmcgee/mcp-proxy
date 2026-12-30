#!/usr/bin/env -S uv run --script
"""Run every check in checks.json, or only the ones named.

Usage: check_all.py [--list FILE] [NAME ...]
"""
import argparse
import json
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(check):
    """Return whether the check passed. Its output goes straight to the log."""
    print(f"\n--- {check['name']}", flush=True)
    try:
        done = subprocess.run(
            check["run"], cwd=ROOT / check.get("in", "."), stderr=subprocess.STDOUT,
        )
        return done.returncode == 0
    except OSError as error:
        print(error, flush=True)
        return False


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--list", default=ROOT / "pipeline/checks.json")
    parser.add_argument("names", nargs="*")
    options = parser.parse_args()

    checks = json.loads(Path(options.list).read_text())
    names = [check["name"] for check in checks]
    if not names or len(set(names)) != len(names):
        return "the list of checks is empty or has two with the same name"
    if unknown := set(options.names) - set(names):
        return f"no check named {', '.join(sorted(unknown))}"
    if options.names:
        checks = [check for check in checks if check["name"] in options.names]

    failed = []
    summary = []
    for check in checks:
        start = time.monotonic()
        passed = run(check)
        if not passed:
            failed.append(check["name"])
        summary.append(f"{'pass' if passed else 'FAIL'}  {check['name']}  {time.monotonic() - start:.0f}s")

    print("\n" + "\n".join(summary))
    if failed:
        print(f"{len(failed)} of {len(checks)} checks failed: {', '.join(failed)}")
        return 1
    print(f"all {len(checks)} checks passed")


if __name__ == "__main__":
    sys.exit(main())
