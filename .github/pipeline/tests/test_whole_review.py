import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import whole_review

FINDING = {
    "title": "Words are counted in two places",
    "why": "Both split on spaces. @someone",
    "places": ["src/a.rs: fn count", "src/b.rs: fn total"],
    "kind": "enhancement",
}


class Write(unittest.TestCase):
    def test_a_finding_becomes_an_issue_that_waits_to_be_sorted(self):
        issue = whole_review.write_issue(FINDING, "https://example.com/run")
        self.assertEqual(
            (issue["title"], issue["labels"]), ("Words are counted in two places", ["enhancement", "triage"])
        )
        for part in ["src/a.rs: fn count", "src/b.rs: fn total", "https://example.com/run"]:
            self.assertIn(part, issue["body"])
        self.assertNotIn("@someone", issue["body"])

    def test_a_strangers_issue_never_reaches_the_whole_reviewer(self):
        def by(login, association):
            return {"title": login, "state": "open", "user": {"login": login}, "author_association": association}

        found = [by("stranger", "NONE"), by("github-actions[bot]", "NONE"), by("owner", "OWNER")]
        self.assertEqual(whole_review.reported(found), ["github-actions[bot]", "owner"])

    def test_only_finished_milestones_wait_for_their_review(self):
        def issue(milestone, state, *labels):
            return {
                "title": f"{state} in {milestone}",
                "milestone": {"number": milestone},
                "state": state,
                "labels": [{"name": name} for name in labels],
                "user": {"login": "me"},
                "author_association": "OWNER",
            }

        lists = {
            "issues?state=all": [
                issue(1, "closed"),
                issue(2, "open"),
                issue(3, "closed", "triage"),
                {**issue(2, "open"), "title": "a pull request", "pull_request": {}},
            ],
            "milestones?state=open": [
                {"number": 1, "state": "open", "description": "docs/superpowers/plans/first.md"},
                {"number": 2, "state": "open", "description": "docs/superpowers/plans/second.md"},
                {"number": 3, "state": "open", "description": "Not planned yet"},
            ],
        }
        with (
            mock.patch.object(whole_review.github, "pages", lambda path: lists[path.split("/")[-1]]),
            mock.patch.object(whole_review.github, "output") as output,
        ):
            whole_review.start("me/app")
        self.assertEqual([each.args for each in output.call_args_list], [("milestones", [1]), ("known", ["open in 2"])])

    def test_the_findings_are_filed_before_the_milestone_is_closed(self):
        found = [FINDING, {**FINDING, "title": "Other"}]
        with (
            mock.patch.object(whole_review.github, "call", autospec=True, return_value={"html_url": "x"}) as call,
            mock.patch.object(whole_review.github, "handed_on", {"whole": {"findings": found}}.__getitem__),
            mock.patch.dict("os.environ", MILESTONES="[1]", RUN="run"),
        ):
            whole_review.file("me/app")
        self.assertEqual(
            [each.args[:2] for each in call.call_args_list],
            [("POST", "repos/me/app/issues")] * 2 + [("PATCH", "repos/me/app/milestones/1")],
        )
        self.assertEqual(call.call_args.args[2], {"state": "closed"})

    def test_a_milestone_stays_open_if_the_app_was_too_long_to_review(self):
        answer = {"failed": "It's too long for a reviewer to read", "log": ""}
        with (
            mock.patch.object(whole_review.github, "call", autospec=True) as call,
            mock.patch.object(whole_review.github, "handed_on", {"whole": answer}.__getitem__),
            mock.patch.dict("os.environ", MILESTONES="[1]", RUN="run"),
            self.assertRaises(LookupError),
        ):
            whole_review.file("me/app")
        call.assert_not_called()

    def test_a_milestone_that_ends_during_the_review_waits_for_its_own(self):
        ended = {"title": "Late", "milestone": {"number": 2}, "state": "closed", "labels": []}
        lists = {"issues?state=all": [ended], "milestones?state=open": [{"number": 1}, {"number": 2}]}
        with (
            mock.patch.object(whole_review.github, "pages", lambda path: lists[path.split("/")[-1]]),
            mock.patch.object(whole_review.github, "call", autospec=True) as call,
            mock.patch.object(whole_review.github, "handed_on", {"whole": {"findings": []}}.__getitem__),
            mock.patch.dict("os.environ", MILESTONES="[1]", RUN="run"),
        ):
            whole_review.file("me/app")
        self.assertEqual([each.args[1] for each in call.call_args_list], ["repos/me/app/milestones/1"])


if __name__ == "__main__":
    unittest.main()
