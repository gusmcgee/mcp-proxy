import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import sort_issues

PLANNED = {"number": 3, "title": "Now", "state": "open", "description": "Built as in docs/superpowers/plans/now.md."}
LATER = {"number": 5, "title": "Later", "state": "open", "description": "What it will do."}
UNRELEASED = {
    "number": 2,
    "title": "Done",
    "state": "closed",
    "closed_at": "2026-01-01T00:00:00Z",
    "description": None,
}
MILESTONES = [PLANNED, LATER, UNRELEASED]


def issue(number, milestone=None, labels=("triage",), **more):
    return {
        "number": number,
        "id": number * 100,
        "title": f"Issue {number}",
        "body": f"Text of {number}",
        "milestone": milestone,
        "state": "open",
        "labels": [{"name": name} for name in labels],
        "user": {"login": "me"},
        "author_association": "OWNER",
        **more,
    }


def by_a_stranger(number):
    return issue(number, user={"login": "stranger"}, author_association="NONE")


def answer(number, milestone: int | None = 3, kind="bug", waits=False, blocked_by=(), why="Because."):
    return {
        "number": number,
        "milestone": milestone,
        "kind": kind,
        "waits_for_the_plan": waits,
        "blocked_by": list(blocked_by),
        "why": why,
    }


class GitHub:
    def __init__(self, found, blocked_by=None):
        self.issues = {each["number"]: each for each in found}
        self.blocked_by = blocked_by or {}
        self.written = []

    def pages(self, path):
        what = path.removeprefix("repos/me/app/")
        if what.endswith("/dependencies/blocked_by"):
            return [self.issues[number] for number in self.blocked_by.get(int(what.split("/")[1]), [])]
        return {
            "issues?state=all": list(self.issues.values()),
            "milestones?state=open": [each for each in MILESTONES if each["state"] == "open"],
            "milestones?state=closed": [each for each in MILESTONES if each["state"] == "closed"],
            "releases": [],
        }[what]

    def call(self, method, path, data=None, safe_to_repeat=False):
        self.written.append((method, path.removeprefix("repos/me/app/issues/"), data))


class Start(unittest.TestCase):
    def start(self, *found):
        there = GitHub(found)
        with tempfile.TemporaryDirectory() as folder, contextlib.chdir(folder):
            with (
                mock.patch.object(sort_issues.github, "pages", there.pages),
                mock.patch.object(sort_issues.github, "output") as output,
            ):
                sort_issues.start("me/app")
            (name, numbers) = output.call_args.args
            self.assertEqual(name, "numbers")
            return numbers, json.loads(Path(sort_issues.MATERIAL).read_text())

    def test_every_issue_that_is_not_sorted_is_sorted_and_not_only_the_new_one(self):
        numbers, material = self.start(
            issue(1),
            issue(2, PLANNED, ["bug"]),
            issue(3, PLANNED, ["triage", "bug"]),
            issue(4, LATER, ["triage", "bug"]),
            issue(5, LATER, []),
            issue(6, state="closed"),
            issue(7, LATER, ["waits for plan", "bug"]),
            issue(8, PLANNED, ["waits for plan", "bug"]),
        )
        self.assertEqual(numbers, [1, 3, 4, 5, 8])
        self.assertIn("Text of 1", material["Issues to sort"])
        self.assertNotIn("Text of 2", material["Issues to sort"])
        self.assertIn("Text of 2", material["Other open issues"])
        self.assertNotIn("Text of 6", str(material))

    def test_an_issue_that_waits_for_an_answer_is_not_asked_about_again(self):
        numbers, material = self.start(issue(1, labels=["triage", "question"]))
        self.assertEqual(numbers, [])
        self.assertIn("Text of 1", material["Other open issues"])

    def test_claude_never_sees_a_strangers_issue(self):
        numbers, material = self.start(by_a_stranger(1), issue(2))
        self.assertEqual(numbers, [2])
        self.assertNotIn("Text of 1", str(material))

    def test_claude_knows_which_milestone_is_current_planned_or_waits_for_its_release(self):
        shown = {each["number"]: each for each in json.loads(self.start()[1]["Milestones"])}
        self.assertEqual({number for number, each in shown.items() if each["planned"]}, {2, 3})
        self.assertEqual({number for number, each in shown.items() if each["current"]}, {3})
        self.assertEqual({number for number, each in shown.items() if each["waits_for_its_release"]}, {2})


class Apply(unittest.TestCase):
    def apply(self, found, answers, asked=None, blocked_by=None, fails=False):
        there = GitHub(found, blocked_by)
        numbers = [each["number"] for each in answers] if asked is None else asked
        with (
            mock.patch.object(sort_issues.github, "pages", there.pages),
            mock.patch.object(sort_issues.github, "call", there.call),
            mock.patch.object(sort_issues.github, "handed_on", {"sort": {"findings": answers}}.__getitem__),
            mock.patch.dict(os.environ, NUMBERS=json.dumps(numbers)),
            contextlib.redirect_stdout(io.StringIO()),
            self.assertRaises(SystemExit) if fails else contextlib.nullcontext(),
        ):
            sort_issues.apply("me/app")
        return there.written

    def test_an_issue_in_a_planned_milestone_is_ready_and_the_milestone_comes_last(self):
        self.assertEqual(
            self.apply([issue(1)], [answer(1)]),
            [
                ("POST", "1/labels", {"labels": ["bug"]}),
                ("DELETE", "1/labels/triage", None),
                ("PATCH", "1", {"milestone": 3}),
            ],
        )

    def test_an_issue_in_an_unplanned_milestone_waits_for_its_plan_unless_claude_says_it_cannot(self):
        self.assertEqual(
            self.apply([issue(1, labels=[])], [answer(1, 5, waits=True)]),
            [("POST", "1/labels", {"labels": ["bug", "waits for plan"]}), ("PATCH", "1", {"milestone": 5})],
        )
        self.assertEqual(
            self.apply([issue(1)], [answer(1, 5)]),
            [
                ("POST", "1/labels", {"labels": ["bug"]}),
                ("DELETE", "1/labels/triage", None),
                ("PATCH", "1", {"milestone": 5}),
            ],
        )

    def test_nothing_waits_for_a_plan_that_exists(self):
        self.assertNotIn("waits for plan", str(self.apply([issue(1, labels=[])], [answer(1, waits=True)])))
        self.assertEqual(
            self.apply([issue(1, PLANNED, ["waits for plan", "bug"])], [answer(1, waits=True)]),
            [("DELETE", "1/labels/waits%20for%20plan", None)],
        )

    def test_an_issue_filed_with_a_milestone_waits_for_its_plan_only_if_claude_says_so(self):
        filed = issue(1, LATER, ["triage", "bug"])
        self.assertEqual(self.apply([filed], [answer(1, 5)]), [("DELETE", "1/labels/triage", None)])
        self.assertEqual(
            self.apply([filed], [answer(1, 5, waits=True)]),
            [("POST", "1/labels", {"labels": ["waits for plan"]}), ("DELETE", "1/labels/triage", None)],
        )

    def test_what_has_to_be_fixed_before_the_release_can_go_into_the_milestone_that_waits_for_it(self):
        self.assertIn(("PATCH", "1", {"milestone": 2}), self.apply([issue(1)], [answer(1, 2)]))

    def test_a_label_or_milestone_that_someone_chose_stays(self):
        chosen = issue(1, LATER, ["triage", "documentation"])
        self.assertEqual(
            self.apply([chosen], [answer(1, 3)]),
            [("POST", "1/labels", {"labels": ["bug"]}), ("DELETE", "1/labels/triage", None)],
        )
        self.assertEqual(
            self.apply([issue(1, LATER, ["triage", "bug", "waits for plan"])], [answer(1, 5)]),
            [("DELETE", "1/labels/triage", None)],
        )
        self.assertEqual(
            self.apply([issue(1, labels=["enhancement"])], [answer(1)]), [("PATCH", "1", {"milestone": 3})]
        )
        self.assertEqual(
            self.apply([issue(1, PLANNED, ["triage", "enhancement"])], [answer(1, 5, waits=True)]),
            [("DELETE", "1/labels/triage", None)],
        )

    def test_an_issue_that_someone_sorted_or_closed_in_the_meantime_is_left_alone(self):
        for since in (
            issue(1, PLANNED, ["bug"]),
            issue(1, state="closed"),
            issue(1, labels=["question"]),
            by_a_stranger(1),
        ):
            self.assertEqual(self.apply([since], [answer(1)]), [])

    def test_an_issue_that_needs_a_decision_gets_a_comment_that_pings_nobody_and_stays_unsorted(self):
        self.assertEqual(
            [
                (method, path, *(data or {}))
                for method, path, data in self.apply([issue(1)], [answer(1, None, why="Same as #2, @someone.")])
            ],
            [("POST", "1/comments", "body"), ("POST", "1/labels", "labels")],
        )
        comment, label = self.apply([issue(1)], [answer(1, None, why="Same as #2, @someone.")])
        self.assertIn("Same as #2", comment[2]["body"])
        self.assertNotIn("@someone", comment[2]["body"])
        self.assertEqual(label[2], {"labels": ["question"]})

    def test_what_blocks_it_is_linked_once_and_first(self):
        found = [issue(1), issue(2, PLANNED, []), issue(4, PLANNED, [])]
        written = self.apply(found, [answer(1, blocked_by=[2, 4])], blocked_by={1: [4]})
        self.assertEqual(written[0], ("POST", "1/dependencies/blocked_by", {"issue_id": 200}))
        self.assertEqual(len([path for _, path, _ in written if "blocked_by" in path]), 1)

    def test_old_issues_that_wait_for_each_other_do_not_stop_it(self):
        found = [issue(1), issue(2, PLANNED, []), issue(4, PLANNED, [])]
        written = self.apply(found, [answer(1, blocked_by=[2])], blocked_by={2: [4], 4: [2]})
        self.assertIn(("PATCH", "1", {"milestone": 3}), written)

    def test_two_new_issues_can_wait_for_each_other_in_one_direction(self):
        found = [issue(1), issue(2)]
        written = self.apply(found, [answer(1, blocked_by=[2]), answer(2)])
        self.assertIn(("POST", "1/dependencies/blocked_by", {"issue_id": 200}), written)
        written = self.apply(found, [answer(1, blocked_by=[2]), answer(2, blocked_by=[1])], fails=True)
        self.assertEqual(written, [])

    def test_a_wrong_answer_changes_nothing_on_its_issue_fails_the_run_and_spares_the_others(self):
        found = [
            issue(1),
            issue(2),
            issue(4, LATER),
            issue(6, PLANNED, state="closed"),
            issue(7, PLANNED, []),
            by_a_stranger(8),
            issue(9),
        ]
        wrong = {
            "a milestone that isn't there": answer(1, 4),
            "blocked by itself": answer(1, blocked_by=[1]),
            "blocked by a later milestone": answer(1, blocked_by=[4]),
            "blocked by a closed issue": answer(1, blocked_by=[6]),
            "blocked by an unsorted issue": answer(1, blocked_by=[9]),
            "blocked by a stranger's issue": answer(1, blocked_by=[8]),
            "blocked by an issue that waits for it": answer(1, blocked_by=[7]),
            "blocked by nothing": answer(1, blocked_by=[99]),
        }
        for name, each in wrong.items():
            with self.subTest(name):
                written = self.apply(found, [each, answer(2)], blocked_by={7: [4], 4: [1]}, fails=True)
                self.assertEqual({path.split("/")[0] for _, path, _ in written}, {"2"})

    def test_an_answer_that_leaves_out_or_adds_an_issue_changes_nothing(self):
        found = [issue(1), issue(2)]
        self.assertEqual(self.apply(found, [answer(1)], asked=[1, 2], fails=True), [])
        self.assertEqual(self.apply(found, [answer(1), answer(2)], asked=[1], fails=True), [])
        self.assertEqual(self.apply(found, [answer(1), answer(1, 5)], asked=[1], fails=True), [])
        self.assertEqual(self.apply(found, [], asked=[1], fails=True), [])


if __name__ == "__main__":
    unittest.main()
