import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1]))
import step_review

FINDING = {"title": "Words are counted in two places", "why": "Both split on spaces. @someone", "places": ["src/a.rs: fn count", "src/b.rs: fn total"]}


class Write(unittest.TestCase):
    def test_a_finding_becomes_an_issue_that_waits_to_be_sorted(self):
        issue = step_review.write_issue(FINDING, "https://example.com/run")
        self.assertEqual((issue["title"], issue["labels"]), ("Words are counted in two places", ["triage"]))
        for part in ["src/a.rs: fn count", "src/b.rs: fn total", "https://example.com/run"]:
            self.assertIn(part, issue["body"])
        self.assertNotIn("@someone", issue["body"])

    def test_the_prompt_names_what_is_already_reported(self):
        prompt = step_review.write_prompt("the design", "house rules", ["Old one"])
        for part in ["the design", "house rules", "Old one"]:
            self.assertIn(part, prompt)


if __name__ == "__main__":
    unittest.main()
