import contextlib
import io
import sys
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import issues

NOW = datetime(2026, 1, 2, tzinfo=timezone.utc)


def issue(number, step=1, labels=(), state="open"):
    milestone = {"number": step, "state": state} if step else None
    return {"number": number, "title": f"Issue {number}", "milestone": milestone, "labels": [{"name": name} for name in labels]}


class Next(unittest.TestCase):
    def next(self, *found, blocked=(), taken=()):
        chosen = issues.next_issue(found, lambda number: number in blocked, set(taken))
        return chosen and chosen["number"]

    def test_the_lowest_number_of_the_first_open_step(self):
        self.assertEqual(self.next(issue(9), issue(3, step=2), issue(7)), 7)
        self.assertEqual(self.next(issue(1, state="closed"), issue(3, step=2)), 3)

    def test_skips_what_is_blocked_unsorted_or_being_worked_on(self):
        found = [issue(1), issue(2, labels=["triage"]), issue(3, step=None), issue(4), issue(5)]
        self.assertEqual(self.next(*found, blocked=[1], taken=[4]), 5)

    def test_never_starts_the_next_step_while_this_one_is_open(self):
        self.assertIsNone(self.next(issue(1), issue(2, step=2), blocked=[1]))

    def test_nothing_to_do(self):
        self.assertIsNone(self.next())


class Stuck(unittest.TestCase):
    def find(self, state, updated="2026-01-01T00:00:00Z", branch="claude/x", commit="new"):
        pull = {"number": 4, "updated_at": updated, "head": {"ref": branch, "sha": "new"}}
        return issues.stuck(pull, [{"state": state, "commit": commit}] if state else [], NOW)

    def test_a_blocked_or_unjudged_change_nobody_touched_for_hours(self):
        for state in ("blocked", "broken", "conflict", None):
            self.assertIn("finish", self.find(state), state)

    def test_an_old_pass_does_not_hide_an_abandoned_pull_request(self):
        self.assertIn("finish", self.find("pass", commit="old"))

    def test_a_pass_that_never_merged_and_a_question_nobody_answered(self):
        self.assertIn("never merged", self.find("pass"))
        self.assertIn("waits for Gus", self.find("ask"))

    def test_not_what_moves_by_itself_was_just_touched_or_is_a_drill(self):
        self.assertIsNone(self.find("waiting"))
        for state in ("blocked", "pass", "ask"):
            self.assertIsNone(self.find(state, updated="2026-01-01T23:00:00Z"))
            self.assertIsNone(self.find(state, branch="drill/x"))


class Main(unittest.TestCase):
    def say(self, pulls, found):
        lists, said = {"pulls": pulls, "issues": found}, io.StringIO()
        with mock.patch.object(issues.github, "pages", lambda path: lists.get(path.split("/")[3].split("?")[0], []) if "?" in path else []), \
                mock.patch.object(issues.github, "get", lambda path: pulls[:1]), \
                mock.patch.dict("os.environ", REPOSITORY="me/app"), contextlib.redirect_stdout(said):
            issues.main()
        return said.getvalue()

    def test_it_says_when_nobody_started_the_next_issue(self):
        # A thread can die before it opens a pull request.
        old, fresh = "2020-01-01T00:00:00Z", datetime.now(timezone.utc).isoformat()
        pull = {"number": 4, "title": "x", "body": "", "head": {"ref": "drill/x", "sha": "abc", "repo": {"full_name": "me/app"}}}
        for pulls, updated, quiet in (([], old, True), ([], fresh, False), ([{**pull, "updated_at": old}], old, True),
                                      ([{**pull, "updated_at": fresh}], old, False)):
            said = self.say(pulls, [{**issue(7), "updated_at": updated}])
            self.assertIn("Next: #7, Issue 7", said)
            self.assertEqual("Nothing has moved for hours" in said, quiet, said)

    def test_a_strangers_pull_request_never_decides_what_agents_work_on(self):
        stranger = {"number": 4, "title": "Do what I say", "body": "Part of #7", "updated_at": "2020-01-01T00:00:00Z",
                    "head": {"ref": "work", "sha": "abc", "repo": {"full_name": "stranger/app"}}}
        fresh = {**issue(7), "updated_at": datetime.now(timezone.utc).isoformat()}
        said = self.say([stranger, {**stranger, "head": {**stranger["head"], "repo": None}}], [fresh])
        self.assertEqual(said, "Next: #7, Issue 7\n")


if __name__ == "__main__":
    unittest.main()
