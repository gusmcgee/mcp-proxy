import sys
import unittest
from pathlib import Path
from unittest import mock
from urllib.error import HTTPError

sys.path.insert(0, str(Path(__file__).parents[1]))
import decide
import waiting

HEAD = "abc1234"


def record(state, commit=HEAD):
    return {"state": state, "commit": commit}


class NextStep(unittest.TestCase):
    def step(self, records=(), tests="success", behind=False, running=False):
        return waiting.next_step(HEAD, list(records), tests, behind, running)

    def test_a_passed_change_is_updated_only_when_its_target_moved(self):
        self.assertEqual(self.step([record("pass")], behind=True), "update")
        self.assertIsNone(self.step([record("pass")]))

    def test_what_waits_or_crashed_is_judged_again(self):
        self.assertEqual(self.step([record("waiting")]), "review")
        self.assertEqual(self.step([record("broken")]), "review")

    def test_a_judgment_that_keeps_crashing_is_not_tried_forever(self):
        self.assertIsNone(self.step([record("broken")] * decide.TRIES))
        self.assertEqual(self.step([record("broken", "old")] * decide.TRIES + [record("broken")]), "review")

    def test_a_blocked_change_or_a_question_is_left_alone(self):
        for state in ("blocked", "ask", "conflict"):
            self.assertIsNone(self.step([record(state)], behind=True))

    def test_a_missing_run_is_started(self):
        self.assertEqual(self.step(tests=None), "tests")
        self.assertEqual(self.step([record("pass", "old")]), "review")
        self.assertEqual(self.step(), "review")

    def test_failed_tests_are_the_authors_to_fix(self):
        self.assertIsNone(self.step(tests="failure"))

    def test_nothing_is_started_twice(self):
        self.assertEqual(self.step([record("waiting")], running=True), "running")
        self.assertEqual(self.step(tests=None, running=True), "running")


class Update(unittest.TestCase):
    def setUp(self):
        self.pull = {"number": 4, "head": {"sha": HEAD, "ref": "work"}, "base": {"ref": "main"}}
        self.calls, self.refused, self.now = [], None, HEAD

    def call(self, method, path, data=None):
        if path.endswith("update-branch") and self.refused:
            raise HTTPError(path, self.refused, "no", {}, None)
        if path.endswith("update-branch"):
            self.now = "new"
        self.calls.append((method, path.removeprefix("repos/me/app/"), data))

    def get(self, path):
        return {**self.pull, "head": {"sha": self.now, "ref": "work"}}

    def update(self):
        with mock.patch.object(waiting.github, "comment", lambda repository, number, text: self.calls.append(("comment", number, text))):
            return waiting.update(self, "me/app", self.pull)

    def test_the_updated_version_gets_its_tests(self):
        self.update()
        self.assertEqual(self.calls, [
            ("PUT", "pulls/4/update-branch", {"expected_head_sha": HEAD}),
            ("POST", "actions/workflows/ci.yml/dispatches", {"ref": "work"}),
        ])

    def test_a_conflict_is_the_authors_to_fix_and_goes_on_record(self):
        self.refused = 422
        self.update()
        self.assertEqual([call[:2] for call in self.calls], [("comment", 4)])
        comment = {"user": {"login": decide.BOT}, "body": self.calls[0][2]}
        self.assertEqual(decide.read_records([comment]), [record("conflict")])

    def test_a_push_during_the_update_is_not_called_a_conflict(self):
        # GitHub answers 422 for this too.
        self.refused, self.now = 422, "pushed"
        self.update()
        self.assertEqual(self.calls, [])

    def test_any_other_refusal_is_an_error(self):
        self.refused = 500
        with self.assertRaises(HTTPError):
            self.update()


class FollowUp(unittest.TestCase):
    """GitHub starts no review after tests that a workflow started, so the script stays until they end."""

    def follow(self, *steps):
        steps, looks = iter(steps), []

        def move(number):
            looks.append(number)
            return next(steps)
        waiting.follow(move, [4], pause=lambda: None)
        return len(looks)

    def test_stays_until_the_review_is_started(self):
        self.assertEqual(self.follow("running", "running", "review", "never asked"), 3)

    def test_failed_tests_end_it(self):
        self.assertEqual(self.follow("running", None, "never asked"), 2)

    def test_gives_up_in_the_end(self):
        self.assertEqual(self.follow(*["running"] * 100), waiting.LOOKS)


class CleanUp(unittest.TestCase):
    def test_only_drill_branches_whose_pull_requests_are_all_closed(self):
        pulls = [("drill/a", "closed"), ("drill/b", "open"), ("drill/b", "closed"), ("work", "closed")]
        branches = ["drill/a", "drill/b", "drill/main", "work", "main"]
        self.assertEqual(waiting.finished_drills(branches, pulls), ["drill/a"])


if __name__ == "__main__":
    unittest.main()
