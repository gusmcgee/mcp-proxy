import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1]))
import old_tests

CONFIG = {"projects": [{"folder": "app", "tests": "app/tests"}], "not_built_yet": "app/list.txt"}
MANIFEST = '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2024"\n'
TEST = "#[test] fn says_three() { assert_eq!(app::n(), 3); }\n"


class OldTests(unittest.TestCase):
    """The tests from before a change, run against the changed code."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.repo = Path(folder.name)
        self.git("init", "-q")
        self.write("app/Cargo.toml", MANIFEST)
        self.write("app/src/lib.rs", "pub fn n() -> u8 { 3 }\n")
        self.write("app/tests/a.rs", TEST)
        self.write("app/list.txt", "")
        self.write(".gitignore", "target/\n")
        subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=self.repo / "app", check=True, capture_output=True)
        self.start = self.commit()

    def git(self, *args):
        done = subprocess.run(
            ["git", "-C", self.repo, "-c", "user.name=t", "-c", "user.email=t@example.com", *args],
            check=True, capture_output=True, text=True,
        )
        return done.stdout.strip()

    def write(self, path, text):
        file = self.repo / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "x")
        return self.git("rev-parse", "HEAD")

    def run_old(self):
        self.commit()
        return old_tests.run(self.repo, self.start, CONFIG)

    def test_says_nothing_when_no_old_test_changed(self):
        self.write("app/src/lib.rs", "pub fn n() -> u8 { 4 }\n")
        self.write("app/tests/new.rs", "#[test] fn other() {}\n")
        self.assertEqual(self.run_old(), [])

    def test_a_test_bent_to_fit_a_broken_app_is_caught(self):
        self.write("app/src/lib.rs", "pub fn n() -> u8 { 4 }\n")
        self.write("app/tests/a.rs", "const N: u8 = 4; #[test] fn says_three() { assert_eq!(app::n(), N); }\n")
        self.assertEqual(self.run_old(), ["Tests from before this change fail on it: a::says_three"])

    def test_a_deleted_or_moved_test_is_caught_too(self):
        self.write("app/src/lib.rs", "pub fn n() -> u8 { 4 }\n")
        (self.repo / "app/tests/a.rs").rename(self.repo / "app/tests/a.rs.old")
        self.assertEqual(self.run_old(), ["Tests from before this change fail on it: a::says_three"])

    def test_tidying_a_test_is_fine(self):
        self.write("app/tests/a.rs", "// Three.\n" + TEST)
        self.assertEqual(self.run_old(), [])

    def test_an_example_that_was_not_built_may_still_fail(self):
        self.write("app/tests/a.rs", TEST + "#[test] fn later() { panic!() }\n")
        self.write("app/list.txt", "a::later\n")
        self.start = self.commit()
        self.write("app/tests/a.rs", "// Tidy.\n" + TEST + "#[test] fn later() { panic!() }\n")
        self.assertEqual(self.run_old(), [])

    def test_old_tests_that_no_longer_build_are_said(self):
        self.write("app/src/lib.rs", "pub fn number() -> u8 { 3 }\n")
        self.write("app/tests/a.rs", TEST.replace("n()", "number()", 1).replace("app::n", "app::number"))
        self.assertEqual(self.run_old(), ["Tests from before this change don't build with it."])


if __name__ == "__main__":
    unittest.main()
