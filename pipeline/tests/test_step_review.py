import json
import sys
import unittest
from pathlib import Path
from unittest import mock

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
            return {"title": login, "state": "open", "user": {"login": login}, "author_association": association}
        found = [by("stranger", "NONE"), by("github-actions[bot]", "NONE"), by("owner", "OWNER")]
        self.assertEqual(step_review.reported(found), ["github-actions[bot]", "owner"])

    def test_only_finished_steps_wait_for_their_review(self):
        def issue(step, state, *labels):
            return {"title": f"{state} in {step}", "milestone": {"number": step}, "state": state, "labels": [{"name": name} for name in labels],
                    "user": {"login": "me"}, "author_association": "OWNER"}
        lists = {"issues?state=all": [issue(1, "closed"), issue(2, "open"), issue(3, "closed", "triage"),
                                      {**issue(2, "open"), "title": "a pull request", "pull_request": {}}],
                 "milestones?state=open": [{"number": 1}, {"number": 2}, {"number": 3}]}
        with mock.patch.object(step_review.github, "pages", lambda path: lists[path.split("/")[-1]]), \
                mock.patch.object(step_review.github, "output") as output:
            step_review.start("me/app")
        self.assertEqual([each.args for each in output.call_args_list], [("steps", [1]), ("known", ["open in 2"])])

    def test_the_findings_are_filed_before_the_step_is_closed(self):
        found = json.dumps([FINDING, {**FINDING, "title": "Other"}])
        with mock.patch.object(step_review.github, "call", return_value={"html_url": "x"}) as call, \
                mock.patch.dict("os.environ", FINDINGS=found, STEPS="[1]", RUN="run"):
            step_review.file("me/app")
        self.assertEqual([each.args[:2] for each in call.call_args_list],
                         [("POST", "repos/me/app/issues")] * 2 + [("PATCH", "repos/me/app/milestones/1")])
        self.assertEqual(call.call_args.args[2], {"state": "closed"})


if __name__ == "__main__":
    unittest.main()
