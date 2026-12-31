import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ".github/pipeline/formatting.py"
UGLY = {"a.py": "x = [1,2]\n", "a.ts": "const x = [1,2]\n"}
NEAT = {"a.py": "x = [1, 2]\n", "a.ts": "const x = [1, 2];\n"}


class Formatting(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.repo = Path(folder.name, "repo")
        self.hooks = Path(folder.name, "hooks")
        self.hooks.mkdir()
        self.env = {
            **os.environ,
            "GIT_CONFIG_SYSTEM": os.devnull,
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_AUTHOR_NAME": "A",
            "GIT_AUTHOR_EMAIL": "a@example.com",
            "GIT_COMMITTER_NAME": "A",
            "GIT_COMMITTER_EMAIL": "a@example.com",
        }
        for path in [SCRIPT, "ruff.toml", ".prettierrc.json", ".prettierignore"]:
            (self.repo / path).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / path, self.repo / path)
        self.git("init", "-q")
        self.git("add", ".")
        self.git("commit", "-q", "-m", "Start")
        self.hook = self.hooks / "pre-commit"
        self.hook.write_text(f"#!/bin/sh\nexec {sys.executable} {SCRIPT} --staged\n")
        self.hook.chmod(0o755)
        self.git("config", "core.hooksPath", str(self.hooks))

    def run_in_repo(self, *command):
        return subprocess.run(command, cwd=self.repo, env=self.env, capture_output=True, text=True, check=False)

    def git(self, *arguments):
        done = self.run_in_repo("git", *arguments)
        self.assertEqual(done.returncode, 0, done.stderr)
        return done.stdout

    def write(self, files):
        for path, text in files.items():
            (self.repo / path).parent.mkdir(parents=True, exist_ok=True)
            (self.repo / path).write_text(text)

    def read(self, files):
        return {path: (self.repo / path).read_text() for path in files}

    def committed(self, files):
        return {path: self.git("show", f"HEAD:{path}") for path in files}

    def refused(self, *arguments):
        before = self.git("rev-parse", "HEAD")
        done = self.run_in_repo("git", "commit", "-m", "Refused", *arguments)
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(self.git("rev-parse", "HEAD"), before)
        return done.stdout + done.stderr

    def test_a_commit_is_formatted_and_leaves_nothing_behind(self):
        self.write(UGLY)
        self.git("add", ".")
        self.git("commit", "-m", "Add")
        self.assertEqual(self.committed(UGLY), NEAT)
        self.assertEqual(self.read(UGLY), NEAT)
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_a_commit_of_everything_changed_is_formatted_too(self):
        self.write(NEAT)
        self.git("add", ".")
        self.git("commit", "-m", "Add")
        self.write({"a.py": "x = [1,3]\n"})
        self.git("commit", "-a", "-m", "Change")
        self.assertEqual(self.committed(["a.py"]), {"a.py": "x = [1, 3]\n"})
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_a_commit_of_named_files_is_formatted_at_the_second_try(self):
        self.write(NEAT)
        self.git("add", ".")
        self.git("commit", "-m", "Add")
        self.write({"a.py": "x = [1,3]\n"})
        self.assertIn("a.py", self.refused("--", "a.py"))
        self.git("commit", "-m", "Change", "--", "a.py")
        self.assertEqual(self.committed(["a.py"]), {"a.py": "x = [1, 3]\n"})
        self.assertEqual(self.git("status", "--porcelain"), "")

    def test_the_part_of_a_file_that_is_not_staged_stays_out(self):
        self.write({"a.py": "x = [1,2]\n"})
        self.git("add", ".")
        unfinished = "x = [1,2]\ny = [3,4]\n"
        self.write({"a.py": unfinished})
        self.git("commit", "-m", "Add")
        self.assertEqual(self.committed(["a.py"]), {"a.py": "x = [1, 2]\n"})
        self.assertEqual(self.read(["a.py"]), {"a.py": unfinished})

    def test_files_outside_the_commit_are_left_alone(self):
        self.write({**UGLY, "b.py": "y = [1,2]\n"})
        self.git("add", "a.py")
        self.git("commit", "-m", "Add")
        self.assertEqual(self.read(["a.ts", "b.py"]), {"a.ts": UGLY["a.ts"], "b.py": "y = [1,2]\n"})

    def test_a_commit_is_refused_for_what_only_a_person_can_fix(self):
        for text, place in [("import os\n\nprint(missing)\n", "b.py:3:7"), ("def (:\n", "b.py:1:5")]:
            with self.subTest(text):
                self.write({"b.py": text})
                self.git("add", ".")
                self.assertIn(place, self.refused())
                self.assertEqual(self.read(["b.py"]), {"b.py": text})

    def test_a_commit_without_the_tools_goes_through_with_a_note(self):
        self.write(UGLY)
        self.git("add", ".")
        self.write_stand_ins("uvx", "npx")
        done = self.run_in_repo("git", "commit", "-m", "Add")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("Ruff", done.stderr)
        self.assertIn("Prettier", done.stderr)
        self.assertEqual(self.committed(UGLY), UGLY)

    def write_stand_ins(self, *programs):
        for program in programs:
            path = self.hooks / program
            path.write_text("#!/bin/sh\nexit 1\n")
            path.chmod(0o755)
        self.env["PATH"] = f"{self.hooks}:{self.env['PATH']}"

    def test_deleted_files_links_and_odd_names_dont_stop_a_commit(self):
        self.write({**NEAT, "a [b] c.ts": UGLY["a.ts"], "-x.py": UGLY["a.py"]})
        self.git("add", ".")
        self.git("commit", "-m", "Add")
        self.assertEqual(self.committed(["a [b] c.ts", "-x.py"]), {"a [b] c.ts": NEAT["a.ts"], "-x.py": NEAT["a.py"]})
        (self.repo / "a.ts").unlink()
        (self.repo / "link.py").symlink_to("a.py")
        self.git("add", ".")
        self.git("commit", "-m", "Delete and link")
        self.assertEqual(self.committed(["link.py"]), {"link.py": "a.py"})

    def test_the_check_fails_until_everything_is_formatted(self):
        for path, ugly in UGLY.items():
            with self.subTest(path):
                self.write({path: ugly})
                check = self.run_in_repo("uv", "run", SCRIPT, "--check")
                self.assertEqual(check.returncode, 1)
                self.assertIn(path, check.stdout + check.stderr)
                self.assertEqual(self.read([path]), {path: ugly})
                self.assertEqual(self.run_in_repo("uv", "run", SCRIPT).returncode, 0)
                self.assertEqual(self.read([path]), {path: NEAT[path]})
                self.assertEqual(self.run_in_repo("uv", "run", SCRIPT, "--check").returncode, 0)

    def test_copies_and_generated_files_are_left_alone(self):
        left = {
            ".claude/skills/a/b.py": UGLY["a.py"],
            ".claude/skills/a/b.js": UGLY["a.ts"],
            "dashboard/src/api.gen.ts": UGLY["a.ts"],
        }
        self.write(left)
        self.assertEqual(self.run_in_repo("uv", "run", SCRIPT, "--check").returncode, 0)
        self.git("add", ".")
        self.git("commit", "-m", "Add")
        self.assertEqual(self.committed(left), left)


if __name__ == "__main__":
    unittest.main()
