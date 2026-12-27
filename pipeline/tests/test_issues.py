import sys
import unittest
from datetime import datetime, timezone
from pathlib import Path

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


class Abandoned(unittest.TestCase):
    def find(self, state, updated="2026-01-01T00:00:00Z", branch="claude/x"):
        pull = {"number": 4, "updated_at": updated, "head": {"ref": branch}}
        return issues.abandoned([(pull, [{"state": state}] if state else [])], NOW)

    def test_a_blocked_or_unjudged_change_nobody_touched_for_hours(self):
        for state in ("blocked", "broken", None):
            self.assertEqual(len(self.find(state)), 1, state)

    def test_not_what_moves_by_itself_waits_for_gus_or_is_a_drill(self):
        for state in ("pass", "ask", "waiting"):
            self.assertEqual(self.find(state), [])
        self.assertEqual(self.find("blocked", updated="2026-01-01T23:00:00Z"), [])
        self.assertEqual(self.find("blocked", branch="drill/x"), [])


if __name__ == "__main__":
    unittest.main()
