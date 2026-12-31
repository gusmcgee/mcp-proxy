import json
import subprocess
import tempfile
import unittest
from pathlib import Path

CHECKS = json.loads((Path(__file__).parents[1] / "checks.json").read_text())
FORGOTTEN_KEYS = next(check["run"] for check in CHECKS if check["name"] == "forgotten keys")
MADE_UP_KEY = "AKIA" + "Q3EGRJ5KTXZVN7WB"


class ForgottenKeys(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name).resolve()
        self.repo = self.folder / "repo"
        self.git(self.folder, "init", "-q", "repo")
        self.commit("nothing secret")

    def git(self, folder, *command):
        subprocess.run(["git", "-c", "user.name=A", "-c", "user.email=a@example.com", *command], cwd=folder, check=True)

    def commit(self, text):
        (self.repo / "notes.txt").write_text(text)
        self.git(self.repo, "add", ".")
        self.git(self.repo, "commit", "-q", "-m", "Change the notes")

    def assert_finds(self, leaks, folder):
        done = subprocess.run(FORGOTTEN_KEYS, cwd=folder, capture_output=True, text=True, check=False)
        self.assertEqual(done.returncode, 1 if leaks else 0, done.stdout + done.stderr)
        self.assertIn(f"leaks found: {leaks}" if leaks else "no leaks found", done.stderr)

    def test_finds_a_key_that_a_later_commit_deleted(self):
        self.assert_finds(0, self.repo)
        self.commit(f"key = {MADE_UP_KEY}")
        self.commit("nothing secret")
        self.assert_finds(1, self.repo)

    def test_finds_it_from_a_worktree_too(self):
        self.commit(f"key = {MADE_UP_KEY}")
        self.git(self.repo, "worktree", "add", "-q", self.folder / "worktree")
        self.assert_finds(1, self.folder / "worktree")


if __name__ == "__main__":
    unittest.main()
