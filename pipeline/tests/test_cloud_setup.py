import os
import re
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SETUP = ROOT / ".claude/cloud-setup.sh"
CLAUDE = "Co-Authored-By: Claude <noreply@anthropic.com>"
GUS = "Co-authored-by: Gus <81196646+gusmcgee@users.noreply.github.com>"
SESSION = "Claude-Session: https://claude.ai/code/session_01AbC"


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
        # The script writes to HOME, and these stand in for the programs that download and build.
        self.programs = self.folder / "programs"
        self.programs.mkdir()
        self.env |= {"HOME": str(self.folder), "PATH": f"{self.programs}:{os.environ['PATH']}"}
        for program in ["cargo", "docker", "dockerd"]:
            self.stand_in(program, "exit 1")
        self.run_in(self.folder, "git", "init", "-q", "repo")
        self.set_up()

    def run_in(self, folder, *command):
        done = subprocess.run(command, cwd=folder, env=self.env, capture_output=True, text=True)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout

    def stand_in(self, program, then):
        """Put a program in place that writes down how it was called, and then does this."""
        path = self.programs / program
        path.write_text(f'#!/bin/sh\necho "$(basename "$PWD"): {program} $*" >> "{self.folder}/calls"\n{then}\n')
        path.chmod(0o755)

    def calls(self):
        return (self.folder / "calls").read_text()

    def set_up(self, *seconds):
        (self.folder / "calls").unlink(missing_ok=True)
        self.run_in(self.folder, "bash", str(SETUP), str(self.folder / "hooks"), *seconds)

    def commit(self, *options):
        self.run_in(self.folder / "repo", "git", "commit", "-q", "--allow-empty", *options)
        return self.run_in(self.folder / "repo", "git", "log", "-1", "--format=%B").strip().split("\n")

    def test_a_commit_credits_gus_beside_claude(self):
        self.assertEqual(self.commit("-m", f"Add a thing\n\n{CLAUDE}"), ["Add a thing", "", CLAUDE, GUS])

    def test_a_commit_has_no_link_to_the_session(self):
        for message, expected in [
            (f"Add a thing\n\nWhy.\n\n{CLAUDE}\n{SESSION}", ["Add a thing", "", "Why.", "", CLAUDE, GUS]),
            (f"Add a thing\n\n{SESSION}", ["Add a thing", "", GUS]),
            ("Drop the Claude-Session: line", ["Drop the Claude-Session: line", "", GUS]),
        ]:
            with self.subTest(message):
                self.assertEqual(self.commit("-m", message), expected)

    def test_amending_a_commit_credits_gus_only_once(self):
        self.commit("-m", "Add a thing")
        self.assertEqual(self.commit("--amend", "--no-edit"), ["Add a thing", "", GUS])

    def test_setting_up_twice_changes_nothing(self):
        self.set_up()
        self.assertEqual(self.commit("-m", "Add a thing"), ["Add a thing", "", GUS])

    def test_failed_downloads_dont_stop_a_thread(self):
        # In setUp, every one of them failed.
        self.assertIn("backend: cargo test --no-run", self.calls())
        self.assertEqual(self.commit("-m", "Add a thing"), ["Add a thing", "", GUS])

    def test_slow_downloads_dont_stop_a_thread(self):
        for program in ["cargo", "docker", "dockerd"]:
            self.stand_in(program, "exec sleep 60")
        start = time.monotonic()
        self.set_up("1")
        self.assertLess(time.monotonic() - start, 30)

    def test_everything_a_build_waits_for_is_there(self):
        self.stand_in("cargo", "exit 0")
        self.stand_in("docker", "exit 0")
        self.stand_in("dockerd", f'echo $$ > "{self.folder}/dockerd"\nexec sleep 60')
        self.set_up()
        with self.assertRaises(ProcessLookupError, msg="dockerd still runs"):
            os.kill(int((self.folder / "dockerd").read_text()), 0)
        calls = self.calls()
        self.assertIn("backend: cargo clippy --all-targets --locked", calls)
        self.assertIn("backend: cargo test --no-run --locked", calls)
        self.assertRegex(calls, r"docker build .*test-servers\n")
        postgres = re.search(r'"(postgres:.+)"', (ROOT / "backend/tests/common/mod.rs").read_text())[1]
        self.assertIn(f"docker pull {postgres}\n", calls)

    def test_later_builds_find_what_was_built(self):
        self.assertIn('target-dir = "/opt/target"', (self.folder / ".cargo/config.toml").read_text())


if __name__ == "__main__":
    unittest.main()
