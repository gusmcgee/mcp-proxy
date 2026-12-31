import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).parents[1] / "check_all.py"
PASS = [sys.executable, "-c", "print('fine')"]
FAIL = [sys.executable, "-c", "raise SystemExit('broken here')"]


class CheckAll(unittest.TestCase):
    def run_with(self, checks, *args):
        with tempfile.NamedTemporaryFile("w", suffix=".json") as file:
            json.dump(checks, file)
            file.flush()
            return subprocess.run(
                [sys.executable, SCRIPT, "--list", file.name, *args],
                capture_output=True,
                text=True,
                check=False,
            )

    def test_passes_when_every_check_passes(self):
        done = self.run_with([{"name": "a", "run": PASS}, {"name": "b", "run": PASS}])
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("all 2 checks passed", done.stdout)

    def test_one_failure_fails_the_run_and_the_rest_still_run(self):
        done = self.run_with([{"name": "a", "run": FAIL}, {"name": "b", "run": PASS}])
        self.assertEqual(done.returncode, 1)
        self.assertIn("broken here", done.stdout)
        self.assertIn("pass  b", done.stdout)
        self.assertIn("1 of 2 checks failed: a", done.stdout)

    def test_a_command_that_does_not_exist_is_a_failure(self):
        done = self.run_with([{"name": "a", "run": ["no-such-command-here"]}, {"name": "b", "run": PASS}])
        self.assertEqual(done.returncode, 1)
        self.assertIn("1 of 2 checks failed: a", done.stdout)

    def test_an_empty_list_fails(self):
        self.assertNotEqual(self.run_with([]).returncode, 0)

    def test_two_checks_with_one_name_fail(self):
        done = self.run_with([{"name": "a", "run": PASS}, {"name": "a", "run": PASS}])
        self.assertNotEqual(done.returncode, 0)

    def test_can_run_a_single_check(self):
        done = self.run_with([{"name": "a", "run": FAIL}, {"name": "b", "run": PASS}], "b")
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn("all 1 checks passed", done.stdout)

    def test_an_unknown_name_fails(self):
        done = self.run_with([{"name": "a", "run": PASS}], "typo")
        self.assertNotEqual(done.returncode, 0)

    def test_github_runs_every_check_once(self):
        root = SCRIPT.parents[2]
        jobs = re.findall(r"checks: '(.+)'", (root / ".github/workflows/ci.yml").read_text())
        run = [name for job in jobs for name in re.findall(r'"(.+?)"', job)]
        self.assertCountEqual(
            run, [check["name"] for check in json.loads((root / ".github/pipeline/checks.json").read_text())]
        )


if __name__ == "__main__":
    unittest.main()
