import re
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).parents[3]
sys.path.insert(0, str(ROOT / ".github/pipeline"))
import decide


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
            self.assertNotIn(
                decide.STATUS_NAME, file.read_text(), f"GitHub would take a skipped job in {file.name} for a pass"
            )


if __name__ == "__main__":
    unittest.main()
