import json
import os
import sys
import tempfile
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

    def test_the_prompt_names_what_is_already_reported(self):
        prompt = step_review.write_prompt("the design", "house rules", ["Old one"])
        for part in ["the design", "house rules", "Old one"]:
            self.assertIn(part, prompt)


class Record(unittest.TestCase):
    """A step's milestone is closed once its review is filed, so it is never asked for twice."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(folder.name)
        Path("CLAUDE.md").write_text("rules")

    def review(self, ref, status="done", done=False):
        def issue(step, state, *labels):
            return {"title": f"{state} in {step}", "milestone": {"number": step}, "state": state, "labels": [{"name": name} for name in labels],
                    "user": {"login": "me"}, "author_association": "OWNER"}
        lists = {"issues?state=all": [issue(1, "closed"), issue(2, "open"), issue(3, "closed", "triage"),
                                       {**issue(2, "open"), "title": "a pull request", "pull_request": {}}],
                 "milestones?state=open": [{"number": 1}, {"number": 2}, {"number": 3}]}
        config = mock.patch.object(step_review.review, "HERE", Path(self.make_pipeline()))
        if done:
            lists["milestones?state=open"] = lists["milestones?state=open"][1:]
        with config, mock.patch.object(step_review.github, "pages", lambda path: lists[path.split("/")[-1]]), \
                mock.patch.object(step_review.review, "ask_claude", side_effect=lambda *_: (status, {"findings": [FINDING]})) as self.asked, \
                mock.patch.dict(os.environ, REPOSITORY="me/app", REF=ref):
            step_review.main("review", ".")
        return json.loads(Path("step.json").read_text())

    def make_pipeline(self):
        Path("reviewers").mkdir(exist_ok=True)
        Path("reviewers/step.md").write_text("look")
        Path("reviewers/security.md").write_text("Look for secrets")
        Path("config.json").write_text('{"design": []}')
        return "."

    def test_it_remembers_which_steps_were_finished_when_it_started(self):
        self.assertEqual(self.review("main")["steps"], [1])

    def test_it_knows_only_the_open_issues(self):
        self.review("main")
        prompt = self.asked.call_args.args[1]
        self.assertIn("- open in 2", prompt)
        self.assertNotIn("closed in 1", prompt)
        self.assertNotIn("a pull request", prompt)

    def test_the_whole_app_gets_a_security_review_too(self):
        self.assertEqual(len(self.review("main")["findings"]), 2)
        told = [each.args[0] for each in self.asked.call_args_list]
        self.assertEqual(["secrets" in text for text in told], [False, True])

    def test_a_step_reviewed_a_moment_ago_is_not_reviewed_again(self):
        self.assertEqual(self.review("main", done=True), {"findings": [], "steps": []})
        self.asked.assert_not_called()

    def test_reading_another_branch_reviews_no_step(self):
        self.assertEqual(self.review("work")["steps"], [])

    def test_the_findings_are_filed_before_the_step_is_closed(self):
        Path("step.json").write_text(json.dumps({"findings": [FINDING], "steps": [1]}))
        with mock.patch.object(step_review.github, "call", return_value={"html_url": "x"}) as call, \
                mock.patch.dict(os.environ, REPOSITORY="me/app", RUN="run"):
            step_review.main("file")
        self.assertEqual([each.args[:2] for each in call.call_args_list],
                         [("POST", "repos/me/app/issues"), ("PATCH", "repos/me/app/milestones/1")])
        self.assertEqual(call.call_args.args[2], {"state": "closed"})


if __name__ == "__main__":
    unittest.main()
