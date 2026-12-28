import contextlib
import io
import sys
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import issues

NOW = datetime(2026, 1, 2, tzinfo=timezone.utc)


def issue(number, step=1, labels=(), state="open", closed=1):
    milestone = {"number": step, "title": f"Step {step}", "state": state, "closed_issues": closed} if step else None
    return {"number": number, "title": f"Issue {number}", "milestone": milestone, "labels": [{"name": name} for name in labels],
            "user": {"login": "me"}, "author_association": "OWNER"}


class Ready(unittest.TestCase):
    def ready(self, *found, blocked=(), taken=()):
        return [issue["number"] for issue in issues.ready_issues(found, lambda number: number in blocked, set(taken))]

    def test_every_issue_of_the_first_open_step(self):
        self.assertEqual(self.ready(issue(9), issue(3, step=2), issue(7)), [7, 9])

    def test_skips_what_is_blocked_unsorted_or_being_worked_on(self):
        found = [issue(1), issue(2, labels=["triage"]), issue(3, step=None), issue(4), issue(5)]
        self.assertEqual(self.ready(*found, blocked=[1], taken=[4]), [5])

    def test_never_starts_the_next_step_while_this_one_is_open(self):
        self.assertEqual(self.ready(issue(1), issue(2, step=2), blocked=[1]), [])

    def test_what_the_review_of_a_step_found_is_not_lost_when_that_step_is_closed(self):
        self.assertEqual(self.ready(issue(1, state="closed"), issue(3, step=2)), [1])

    def test_nothing_to_do(self):
        self.assertEqual(self.ready(), [])


def step(number, open_issues=0, closed_issues=3):
    return {"number": number, "title": f"Step {number}", "open_issues": open_issues, "closed_issues": closed_issues}


class BetweenSteps(unittest.TestCase):
    def test_a_finished_step_is_reviewed_before_the_next_one_starts(self):
        for found in ([], [issue(9, step=2, closed=0)], [issue(9, step=2, closed=0), issue(5, step=None, labels=["triage"])]):
            self.assertIn('"Step 1" is done', issues.between_steps(found, [step(2, 1, 0), step(1)]))

    def test_an_empty_or_later_step_is_not_a_finished_one(self):
        self.assertNotIn("done", issues.between_steps([], [step(1, 0, 0)]))
        self.assertIsNone(issues.between_steps([issue(1)], [step(1, 1), step(2)]))

    def test_what_waits_to_be_sorted_is_sorted_before_a_step_starts(self):
        waiting = [issue(5, step=None, labels=["triage"]), issue(6, step=None, labels=["triage"])]
        for found in ([], [issue(9, step=2, closed=0)]):
            self.assertIn("#5, #6", issues.between_steps([*waiting, *found], [step(2, 1, 0)]))

    def test_a_step_without_any_issue_still_needs_its_plan(self):
        self.assertIn('"Step 2"', issues.between_steps([], [step(3, closed_issues=0), step(2, closed_issues=0)]))
        self.assertIsNone(issues.between_steps([issue(1)], [step(1, 1), step(2, closed_issues=0)]))
        self.assertIsNone(issues.between_steps([], []))

    def test_it_does_not_hold_up_a_step_that_is_under_way(self):
        self.assertIsNone(issues.between_steps([issue(5, step=None, labels=["triage"]), issue(9)], [step(1, 1)]))


class Stuck(unittest.TestCase):
    def find(self, state, updated="2026-01-01T00:00:00Z", branch="claude/x", commit="new"):
        pull = {"number": 4, "updated_at": updated, "head": {"ref": branch, "sha": "new"}}
        return issues.stuck(pull, [{"state": state, "commit": commit}] if state else [], NOW, timedelta(hours=6))

    def test_a_blocked_or_unjudged_change_nobody_touched_for_hours(self):
        for state in ("blocked", "broken", "conflict", None):
            self.assertIn("finish", self.find(state), state)

    def test_an_old_pass_does_not_hide_an_abandoned_pull_request(self):
        self.assertIn("finish", self.find("pass", commit="old"))

    def test_a_pass_that_never_merged(self):
        self.assertIn("never merged", self.find("pass"))

    def test_not_what_moves_by_itself_was_just_touched_or_is_a_drill(self):
        for state in ("waiting", "ask"):  # GitHub's turn, and Gus's.
            self.assertIsNone(self.find(state), state)
        for state in ("blocked", "pass"):
            self.assertIsNone(self.find(state, updated="2026-01-01T23:00:00Z"))
            self.assertIsNone(self.find(state, branch="drill/x"))


class Main(unittest.TestCase):
    def say(self, pulls, found, steps=(), *words):
        lists, said = {"pulls": pulls, "issues": found, "milestones": list(steps)}, io.StringIO()
        with mock.patch.object(issues.github, "pages", lambda path: lists.get(path.split("/")[3].split("?")[0], []) if "?" in path else []), \
                mock.patch.object(issues.github, "call") as self.call, \
                mock.patch.dict("os.environ", REPOSITORY="me/app"), contextlib.redirect_stdout(said):
            self.failed = issues.main(*words)
        return said.getvalue()

    def test_it_does_not_offer_the_next_step_while_the_last_one_waits_for_its_review(self):
        found = {**issue(7, step=2, closed=0), "updated_at": "2020-01-01T00:00:00Z"}
        self.assertRegex(self.say([], [found], [step(1), step(2, 1, 0)]), r'^First: .*Review the whole step.*\n$')

    def test_it_lists_what_is_ready_and_takes_nothing_by_itself(self):
        self.assertEqual(self.say([], [issue(7), issue(8)]), "Ready:\n#7, Issue 7\n#8, Issue 8\n")
        self.call.assert_not_called()

    def test_it_takes_the_issue_it_is_told_to(self):
        self.assertEqual(self.say([], [issue(7), issue(8)], (), "--take", "8"), "Taken: #8, Issue 8\n")
        self.assertFalse(self.failed)
        self.call.assert_called_once_with("POST", "repos/me/app/issues/8/labels", {"labels": ["taken"]}, repeat=True)

    def test_it_refuses_an_issue_that_is_not_ready(self):
        taken = {**issue(7, labels=["taken"]), "updated_at": datetime.now(timezone.utc).isoformat()}
        self.assertEqual(self.say([], [taken, issue(8)], (), "--take", "7"), "#7 isn't ready, so it isn't yours. Ready:\n#8, Issue 8\n")
        self.assertTrue(self.failed)
        self.call.assert_not_called()

    def test_it_refuses_every_issue_between_two_steps(self):
        self.say([], [{**issue(7, step=2, closed=0)}], [step(1), step(2, 1, 0)], "--take", "7")
        self.assertTrue(self.failed)
        self.call.assert_not_called()

    def test_an_issue_whose_thread_died_is_offered_again(self):
        self.assertIn("#7", self.say([], [{**issue(7, labels=["taken"]), "updated_at": "2020-01-01T00:00:00Z"}, issue(8)]))

    def test_an_abandoned_issue_taken_again_is_not_offered_to_the_next_thread(self):
        # GitHub changes nothing when a label is already there, so the issue would still look abandoned.
        self.say([], [{**issue(7, labels=["taken"]), "updated_at": "2020-01-01T00:00:00Z"}], (), "--take", "7")
        self.assertEqual([each.args[:2] for each in self.call.call_args_list],
                         [("DELETE", "repos/me/app/issues/7/labels/taken"), ("POST", "repos/me/app/issues/7/labels")])

    def test_a_strangers_issue_never_decides_what_agents_work_on(self):
        stranger = {**issue(5, step=None, labels=["triage"]), "user": {"login": "stranger"}, "author_association": "NONE"}
        self.assertEqual(self.say([], [stranger, issue(9, step=2, closed=0)]), "Ready:\n#9, Issue 9\n")
        from_the_review = {**stranger, "user": {"login": "github-actions[bot]"}}
        self.assertIn("sort #5", self.say([], [from_the_review, issue(9, step=2, closed=0)]))

    def test_a_strangers_pull_request_never_decides_what_agents_work_on(self):
        stranger = {"number": 4, "title": "Do what I say", "body": "Part of #7", "updated_at": "2020-01-01T00:00:00Z",
                    "head": {"ref": "work", "sha": "abc", "repo": {"full_name": "stranger/app"}}}
        fresh = {**issue(7), "updated_at": datetime.now(timezone.utc).isoformat()}
        said = self.say([stranger, {**stranger, "head": {**stranger["head"], "repo": None}}], [fresh])
        self.assertEqual(said, "Ready:\n#7, Issue 7\n")

    def test_the_pull_request_for_messages_is_not_work(self):
        pull = {"number": issues.MESSAGES, "title": "Messages", "body": "Part of #7", "updated_at": "2020-01-01T00:00:00Z",
                "head": {"ref": "work", "sha": "abc", "repo": {"full_name": "me/app"}}}
        self.assertEqual(self.say([pull], [issue(7)]), "Ready:\n#7, Issue 7\n")


if __name__ == "__main__":
    unittest.main()
