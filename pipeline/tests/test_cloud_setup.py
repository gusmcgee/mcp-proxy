import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SETUP = Path(__file__).resolve().parents[2] / ".claude/cloud-setup.sh"
CLAUDE = "Co-Authored-By: Claude <noreply@anthropic.com>"
GUS = "Co-authored-by: Gus <81196646+gusmcgee@users.noreply.github.com>"


class CloudSetup(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        # Stands in for the machine's own git settings, so the test leaves those alone.
        self.env = {
            **os.environ, "GIT_CONFIG_SYSTEM": str(self.folder / "gitconfig"), "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_AUTHOR_NAME": "A", "GIT_AUTHOR_EMAIL": "a@example.com",
            "GIT_COMMITTER_NAME": "A", "GIT_COMMITTER_EMAIL": "a@example.com",
        }
        self.env.pop("GIT_CONFIG_NOSYSTEM", None)
        self.run_in(self.folder, "git", "init", "-q", "repo")
        self.set_up()

    def run_in(self, folder, *command):
        done = subprocess.run(command, cwd=folder, env=self.env, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout

    def set_up(self):
        self.run_in(self.folder, "bash", str(SETUP), str(self.folder / "hooks"))

    def commit(self, *options):
        self.run_in(self.folder / "repo", "git", "commit", "-q", "--allow-empty", *options)
        return self.run_in(self.folder / "repo", "git", "log", "-1", "--format=%B").strip().split("\n")

    def test_a_commit_credits_gus_beside_claude(self):
        self.assertEqual(self.commit("-m", f"Add a thing\n\n{CLAUDE}"), ["Add a thing", "", CLAUDE, GUS])

    def test_amending_a_commit_credits_gus_only_once(self):
        self.commit("-m", "Add a thing")
        self.assertEqual(self.commit("--amend", "--no-edit"), ["Add a thing", "", GUS])

    def test_setting_up_twice_changes_nothing(self):
        self.set_up()
        self.assertEqual(self.commit("-m", "Add a thing"), ["Add a thing", "", GUS])


if __name__ == "__main__":
    unittest.main()
