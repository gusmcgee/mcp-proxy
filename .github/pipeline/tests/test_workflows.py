import itertools
import re
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).parents[3]
sys.path.insert(0, str(ROOT / ".github/pipeline"))
import decide
import github


class Workflows(unittest.TestCase):
    def test_every_action_of_our_own_that_a_workflow_uses_exists(self):
        used = [
            (file.name, action)
            for file in (ROOT / ".github/workflows").glob("*.yml")
            for action in re.findall(r"uses: \./(\S+)", file.read_text())
        ]
        self.assertTrue(used)
        for workflow, action in used:
            with self.subTest(workflow, action=action):
                self.assertTrue((ROOT / action / "action.yml").is_file())

    def test_no_job_has_the_name_that_lets_github_merge(self):
        for file in (ROOT / ".github/workflows").glob("*.yml"):
            self.assertNotRegex(
                file.read_text(),
                rf"(?m)^\s+name:.*{decide.STATUS_NAME}",
                f"GitHub would take a skipped job in {file.name} for a pass",
            )

    def test_a_workflow_that_waits_for_another_names_one_that_exists(self):
        texts = [file.read_text() for file in (ROOT / ".github/workflows").glob("*.yml")]
        names = {re.findall(r"^name: (.+)$", text, re.MULTILINE)[0] for text in texts}
        waited_for = {name for text in texts for name in re.findall(r"^    workflows: \[(.+)\]$", text, re.MULTILINE)}
        self.assertTrue(waited_for)
        self.assertLessEqual(waited_for, names)

    def test_the_check_that_github_requires_has_the_name_its_rule_knows(self):
        self.assertIn("\n    name: Tests passed\n", (ROOT / ".github/workflows/ci.yml").read_text())

    def test_a_check_runs_on_the_machine_that_was_chosen_for_it(self):
        ci = (ROOT / ".github/workflows/ci.yml").read_text()
        job = re.split(r"(?m)^  (?=\w+:$)", ci.split("\n  check:\n", 1)[1])[0]
        self.assertIn("\n    runs-on: ${{ matrix.machine || 'ubuntu-26.04' }}\n", job)

    def test_the_review_takes_an_earlier_pass_back_before_anything_that_can_fail(self):
        review = (ROOT / ".github/workflows/review.yml").read_text()
        first_step = re.split(r"\n      - ", review.split("\n    steps:\n", 1)[1])[0]
        self.assertIn("PUSHED: ${{ github.event.workflow_run.head_sha }}", first_step)
        self.assertIn(
            f'gh api "repos/$REPOSITORY/statuses/$PUSHED" -f state=pending -f context="{decide.STATUS_NAME}"',
            first_step,
        )

    def test_what_claude_or_others_wrote_is_handed_on_only_as_a_file_because_github_drops_an_output_like_a_login(self):
        texts = {file.name: file.read_text() for file in (ROOT / ".github/workflows").glob("*.yml")}
        with_claude = {name: text for name, text in texts.items() if "/run-reviewer\n" in text}
        outputs = {
            name: {
                output
                for block in re.findall(r"(?m)^    outputs:\n((?:^      .+\n)+)", text)
                for output in re.findall(r"(?m)^      (\w+):", block)
            }
            for name, text in with_claude.items()
        }
        short_facts = {
            "review.yml": {"pull", "commit", "reviewers", "said", "decision"},
            "whole-review.yml": {"milestones"},
            "sort-issues.yml": {"numbers"},
        }
        self.assertEqual(outputs, short_facts)
        files = {
            name: re.findall(rf"path: {github.HANDED_ON}/(.+)\.json\n", text) for name, text in with_claude.items()
        }
        self.assertEqual(
            files,
            {
                "review.yml": ["gate", "${{ matrix.reviewer }}"],
                "whole-review.yml": ["whole"],
                "sort-issues.yml": ["sort"],
            },
        )
        self.assertEqual(
            {name: text.count(f"path: {github.HANDED_ON}\n") for name, text in with_claude.items()},
            {"review.yml": 2, "whole-review.yml": 1, "sort-issues.yml": 1},
            "every job that needs a file downloads it",
        )

    def test_every_answer_of_claude_is_searched_for_the_jobs_tokens_right_before_it_is_handed_on(self):
        checked = []
        for file in (ROOT / ".github/workflows").glob("*.yml"):
            steps = re.split(r"\n      - ", file.read_text())
            for before, step in itertools.pairwise(steps):
                if "uses: actions/upload-artifact@" in step and "name: gate\n" not in step:
                    with self.subTest(file.name):
                        self.assertIn("CLAUDES_TOKEN: ${{ secrets.CLAUDE_CODE_OAUTH_TOKEN }}\n", before)
                        self.assertIn("GITHUBS_TOKEN: ${{ github.token }}\n", before)
                        self.assertRegex(before, r"run: uv run \.github/pipeline/review\.py hand-on \S+$")
                    checked.append(file.name)
        self.assertEqual(sorted(checked), ["review.yml", "sort-issues.yml", "whole-review.yml"])


if __name__ == "__main__":
    unittest.main()
