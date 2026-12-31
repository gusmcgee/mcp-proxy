#!/usr/bin/env -S uv run --script
import argparse
import json
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run(check) -> bool:
    print(f"\n--- {check['name']}", flush=True)
    try:
        done = subprocess.run(
            check["run"],
            cwd=ROOT / check.get("in", "."),
            stderr=subprocess.STDOUT,
            check=False,
        )
        return done.returncode == 0
    except OSError as error:
        print(error, flush=True)
        return False


def main():
    parser = argparse.ArgumentParser(description="Run every check in checks.json, or only the ones named.")
    parser.add_argument("--list", default=ROOT / ".github/pipeline/checks.json")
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
