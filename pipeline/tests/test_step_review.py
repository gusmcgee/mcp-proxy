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

    def test_a_strangers_issue_never_reaches_the_step_reviewer(self):
        def by(login, association):
            return {"title": login, "user": {"login": login}, "author_association": association}
        found = [by("stranger", "NONE"), by("github-actions[bot]", "NONE"), by("owner", "OWNER"), {**by("owner", "OWNER"), "pull_request": {}}]
        self.assertEqual(step_review.reported(found), ["github-actions[bot]", "owner"])

    def test_the_prompt_names_what_is_already_reported(self):
        prompt = step_review.write_prompt("the design", "house rules", ["Old one"])
        for part in ["the design", "house rules", "Old one"]:
            self.assertIn(part, prompt)


if __name__ == "__main__":
    unittest.main()
