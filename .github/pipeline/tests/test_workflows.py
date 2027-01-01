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

    def test_the_review_takes_an_earlier_pass_back_before_anything_that_can_fail(self):
        review = (ROOT / ".github/workflows/review.yml").read_text()
        first_step = re.split(r"\n      - ", review.split("\n    steps:\n", 1)[1])[0]
        self.assertIn("PUSHED: ${{ github.event.workflow_run.head_sha }}", first_step)
        self.assertIn(
            f'gh api "repos/$REPOSITORY/statuses/$PUSHED" -f state=pending -f context="{decide.STATUS_NAME}"',
            first_step,
        )

    def test_the_reviews_jobs_hand_on_text_only_as_files_because_github_drops_an_output_that_looks_like_a_login(self):
        review = (ROOT / ".github/workflows/review.yml").read_text()
        outputs = re.findall(r"(?m)^    outputs:\n((?:^      .+\n)+)", review)
        names = {name for block in outputs for name in re.findall(r"(?m)^      (\w+):", block)}
        self.assertEqual(names, {"pull", "commit", "reviewers", "said", "decision"})
        handed_on = re.findall(r"path: (\S+)/(.+)\.json\n", review)
        self.assertEqual(
            handed_on, [(str(github.HANDED_ON), "gate"), (str(github.HANDED_ON), "${{ matrix.reviewer }}")]
        )
        self.assertEqual(review.count(f"path: {github.HANDED_ON}\n"), 2, "the reviewers and the decision read them")


if __name__ == "__main__":
    unittest.main()
