import os
import re
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SETUP = ROOT / ".claude/cloud-setup.sh"
CLAUDE = "Co-Authored-By: Claude <noreply@anthropic.com>"
MAINTAINER = "Co-authored-by: Gus <81196646+gusmcgee@users.noreply.github.com>"
SESSION = "Claude-Session: https://claude.ai/code/session_01AbC"


class CloudSetup(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.env = {
            **os.environ,
            "GIT_CONFIG_SYSTEM": str(self.folder / "gitconfig"),
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_AUTHOR_NAME": "A",
            "GIT_AUTHOR_EMAIL": "a@example.com",
            "GIT_COMMITTER_NAME": "A",
            "GIT_COMMITTER_EMAIL": "a@example.com",
        }
        self.env.pop("GIT_CONFIG_NOSYSTEM", None)
        self.stand_ins = self.folder / "stand-ins"
        self.stand_ins.mkdir()
        self.env |= {"HOME": str(self.folder), "PATH": f"{self.stand_ins}:{os.environ['PATH']}"}
        for program in ["cargo", "docker", "dockerd"]:
            self.stand_in(program, "exit 1")
        self.run_in(self.folder, "git", "init", "-q", "repo")
        self.set_up()

    def run_in(self, folder, *command):
        done = subprocess.run(command, cwd=folder, env=self.env, capture_output=True, text=True, check=False)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout

    def stand_in(self, program, then):
        path = self.stand_ins / program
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

    def test_a_commit_credits_the_maintainer_beside_claude(self):
        self.assertEqual(self.commit("-m", f"Add a thing\n\n{CLAUDE}"), ["Add a thing", "", CLAUDE, MAINTAINER])

    def test_a_commit_has_no_link_to_the_session(self):
        for message, expected in [
            (f"Add a thing\n\nWhy.\n\n{CLAUDE}\n{SESSION}", ["Add a thing", "", "Why.", "", CLAUDE, MAINTAINER]),
            (f"Add a thing\n\n{SESSION}", ["Add a thing", "", MAINTAINER]),
            ("Drop the Claude-Session: line", ["Drop the Claude-Session: line", "", MAINTAINER]),
        ]:
            with self.subTest(message):
                self.assertEqual(self.commit("-m", message), expected)

    def test_amending_a_commit_credits_the_maintainer_only_once(self):
        self.commit("-m", "Add a thing")
        self.assertEqual(self.commit("--amend", "--no-edit"), ["Add a thing", "", MAINTAINER])

    def commit_in_a_repo_with_the_formatting_script(self):
        script = self.folder / "repo/.github/pipeline/formatting.py"
        script.parent.mkdir(parents=True, exist_ok=True)
        script.write_text("")
        return subprocess.run(
            ["git", "commit", "--allow-empty", "-m", "Add a thing"],
            cwd=self.folder / "repo",
            env=self.env,
            capture_output=True,
            text=True,
            check=False,
        )

    def test_a_commit_is_formatted_first_and_can_be_refused(self):
        for uv_says in [0, 1]:
            with self.subTest(uv_says):
                self.stand_in("uv", f"exit {uv_says}")
                self.assertEqual(self.commit_in_a_repo_with_the_formatting_script().returncode, uv_says)
                self.assertIn("repo: uv run .github/pipeline/formatting.py --staged\n", self.calls())

    def test_a_commit_goes_through_with_a_note_where_uv_is_missing(self):
        for program in ["git", "sh", "sed"]:
            (self.stand_ins / program).symlink_to(shutil.which(program) or program)
        self.env["PATH"] = str(self.stand_ins)
        done = self.commit_in_a_repo_with_the_formatting_script()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("uv isn't installed", done.stderr)

    def test_setting_up_twice_changes_nothing(self):
        self.set_up()
        self.assertEqual(self.commit("-m", "Add a thing"), ["Add a thing", "", MAINTAINER])

    def test_failed_downloads_dont_stop_a_thread(self):
        for program in ["cargo", "docker", "dockerd"]:
            self.stand_in(program, "exit 1")
        self.set_up()
        self.assertIn("backend: cargo test --no-run", self.calls())
        self.assertEqual(self.commit("-m", "Add a thing"), ["Add a thing", "", MAINTAINER])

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
        postgres = re.findall(r'"(postgres:.+)"', (ROOT / "backend/tests/common/mod.rs").read_text())[0]
        self.assertIn(f"docker pull {postgres}\n", calls)

    def test_later_builds_find_what_was_built(self):
        self.assertIn('target-dir = "/opt/target"', (self.folder / ".cargo/config.toml").read_text())


if __name__ == "__main__":
    unittest.main()
