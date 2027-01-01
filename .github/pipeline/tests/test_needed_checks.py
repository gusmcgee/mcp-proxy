import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).parents[3]
sys.path.insert(0, str(ROOT / ".github/pipeline"))
import needed_checks

CONFIG = json.loads((ROOT / ".github/pipeline/config.json").read_text())
CHECKS = json.loads((ROOT / CONFIG["checks"]).read_text())
ALL = [check["name"] for check in CHECKS]
ARM = "ubuntu-26.04-arm"


class Needed(unittest.TestCase):
    def needed(self, *paths):
        return [check["name"] for check in needed_checks.needed(CHECKS, CONFIG, paths)]

    def test_documents_are_only_searched_for_keys(self):
        for path in (
            "README.md",
            "docs/running.md",
            "docs/images/home.png",
            "docs/images/logo.svg",
            "LICENSE",
            "docs/superpowers/plans/next.md",
        ):
            self.assertEqual(self.needed(path), ["forgotten keys"], path)

    def test_documents_that_the_pipelines_tests_read_run_those_too(self):
        for path in ("CLAUDE.md", "docs/design.md", ".github/pipeline/reviewers/code.md"):
            self.assertEqual(self.needed(path), ["pipeline", "forgotten keys"], path)

    def test_a_file_that_belongs_to_no_part_runs_everything_also_beside_a_document(self):
        for path in (
            CONFIG["checks"],
            ".github/pipeline/config.json",
            ".github/pipeline/needed_checks.py",
            ".github/workflows/ci.yml",
            ".github/actions/uv/action.yml",
            ".claude/cloud-setup.sh",
            "compose.yaml",
            "rust-toolchain.toml",
            ".gitignore",
            "something/new.txt",
            "docs/script.py",
            "docs/images/draw.py",
            "docs/images/package-lock.json",
            "LICENSE.py",
        ):
            self.assertEqual(self.needed("README.md", path), ALL, path)

    def test_a_part_skips_only_what_never_looks_at_it(self):
        for path, skipped in [
            ("backend/src/lib.rs", {"workflows", "test servers"}),
            ("dashboard/src/main.tsx", {"workflows", "test servers", "backend format", "backend lint"}),
            ("test-servers/server.ts", {"workflows", "dashboard", "backend format", "backend lint"}),
        ]:
            self.assertEqual(set(ALL) - set(self.needed(path)), skipped, path)

    def test_two_parts_need_the_checks_of_both(self):
        both = self.needed("backend/src/lib.rs", "test-servers/server.ts")
        self.assertEqual(set(ALL) - set(both), {"workflows"})

    def test_a_check_that_names_no_files_always_runs(self):
        checks = [*CHECKS, {"name": "new", "job": "New", "run": ["true"]}]
        self.assertIn("new", [check["name"] for check in needed_checks.needed(checks, CONFIG, ["README.md"])])

    def test_every_file_and_folder_that_a_check_names_exists(self):
        for pattern in [*CONFIG["parts"], *(pattern for check in CHECKS for pattern in check.get("only_for", []))]:
            self.assertTrue((ROOT / pattern.strip("/")).exists(), pattern)


class ChangedPaths(unittest.TestCase):
    def test_a_moved_a_deleted_and_an_oddly_named_file_count_with_every_name_they_had(self):
        with tempfile.TemporaryDirectory() as folder:

            def git(*arguments):
                subprocess.run(
                    ["git", "-C", folder, "-c", "user.name=a", "-c", "user.email=a@example.com", *arguments],
                    check=True,
                    capture_output=True,
                )

            git("init", "--quiet")
            for name in ("code.rs", "gone.rs", "same.rs"):
                Path(folder, name).write_text(f"{name}\n" * 20)
            git("add", "--all")
            git("commit", "--quiet", "--message=before")
            git("mv", "code.rs", "code.md")
            git("rm", "--quiet", "gone.rs")
            Path(folder, 'a "b"\né.rs').write_text("x")
            git("add", "--all")
            git("commit", "--quiet", "--message=after")
            self.assertCountEqual(
                needed_checks.changed_paths(folder, "HEAD^"), ["code.rs", "code.md", "gone.rs", 'a "b"\né.rs']
            )


class Main(unittest.TestCase):
    def jobs(self, *arguments, changed=()):
        with (
            mock.patch.object(needed_checks, "changed_paths", return_value=list(changed)),
            mock.patch.object(needed_checks.github, "output") as output,
            mock.patch("builtins.print"),
        ):
            needed_checks.main(*arguments)
        ((name, jobs),) = [call.args for call in output.call_args_list]
        self.assertEqual(name, "jobs")
        return {(job["name"], job.get("machine")): needed_checks.shlex.split(job["checks"]) for job in jobs}

    def test_started_by_hand_everything_runs_once_and_the_app_also_starts_on_arm(self):
        jobs = self.jobs()
        on_arm = jobs.pop((f"Start commands and test servers on {ARM}", ARM))
        self.assertEqual(on_arm, ["starting the app"])
        self.assertEqual({machine for _, machine in jobs}, {None})
        self.assertCountEqual([name for names in jobs.values() for name in names], ALL)

    def test_no_job_has_a_comma_in_its_name_because_github_refuses_it_in_the_key_of_a_cache(self):
        self.assertEqual([name for name, _ in self.jobs() if "," in name], [])

    def test_a_change_runs_nothing_on_arm(self):
        jobs = self.jobs("HEAD^", changed=["compose.yaml"])
        self.assertEqual({machine for _, machine in jobs}, {None})
        self.assertCountEqual([name for names in jobs.values() for name in names], ALL)

    def test_a_job_gets_only_the_checks_that_are_needed(self):
        self.assertEqual(
            self.jobs("HEAD^", changed=["README.md"]),
            {("Vulnerable packages and leaked keys", None): ["forgotten keys"]},
        )


if __name__ == "__main__":
    unittest.main()
