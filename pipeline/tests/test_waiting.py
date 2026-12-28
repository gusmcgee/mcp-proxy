import contextlib
import io
import sys
import unittest
from datetime import datetime, timedelta, timezone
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

    def test_stays_as_long_as_the_tests_take(self):
        self.assertEqual(self.follow(*["running"] * 100, "review"), 101)

    def test_a_hiccup_of_github_does_not_end_it(self):
        looks = []

        def get(path):
            looks.append(path)
            raise OSError("GitHub is down")
        with mock.patch.object(waiting.github, "get", get), mock.patch.dict("os.environ", REPOSITORY="me/app"), \
                mock.patch.object(waiting, "follow") as follow, contextlib.redirect_stdout(io.StringIO()):
            self.assertTrue(waiting.main("4"))
        move = follow.call_args.args[0]
        with mock.patch.object(waiting.github, "get", get), contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(move(4), "running")


def run(commit, conclusion, repository="me/app"):
    return {"head_sha": commit, "conclusion": conclusion, "head_repository": repository and {"full_name": repository}}


class FailedInARow(unittest.TestCase):
    def count(self, *runs):
        return waiting.failed_in_a_row(runs, "me/app")

    def test_counts_versions_back_to_the_last_success(self):
        self.assertEqual(self.count(run("c", "failure"), run("b", "failure"), run("a", "success"), run("0", "failure")), 2)
        self.assertEqual(self.count(run("c", "success"), run("b", "failure")), 0)

    def test_one_version_counts_once_and_an_unfinished_run_not_at_all(self):
        self.assertEqual(self.count(run("c", None), run("c", "cancelled"), run("b", "failure"), run("b", "failure"), run("a", "timed_out")), 2)

    def test_failed_tests_of_a_strangers_copy_never_stop_a_pull_request(self):
        # GitHub lists runs by the branch's name, and a copy can have a branch with the same one.
        self.assertEqual(self.count(run("d", "failure", "stranger/app"), run("c", "failure", None), run("b", "failure")), 1)

    def test_a_retry_that_passed_ends_it(self):
        self.assertEqual(self.count(run("b", "success"), run("b", "failure"), run("a", "failure")), 0)


class Remind(unittest.TestCase):
    """Who has to move, and when that is said."""

    def remind(self, state="blocked", minutes=361, said=0, failed=0, author=decide.BOT, about=HEAD, run=None):
        now = datetime(2026, 1, 2, tzinfo=timezone.utc)
        pull = {"head": {"sha": HEAD, "ref": "work"}, "updated_at": (now - timedelta(minutes=minutes)).isoformat()}
        comments = [{"user": {"login": decide.BOT}, "body": decide.write_record(record(state))}]
        comments += [{"user": {"login": author}, "body": f"x\n\n{waiting.reminder(about)}"}] * said
        return waiting.remind(pull, comments, failed, run, "gus", now)

    def test_a_silent_agent_is_woken_once_and_then_gus_is_told(self):
        first, second = self.remind(), self.remind(said=1)
        self.assertIn("If you wrote this", first)
        self.assertNotIn("@gus", first)
        self.assertIn("@gus", second)
        self.assertIsNone(self.remind(said=2))

    def test_failed_tests_are_said_at_once_and_only_once(self):
        # GitHub doesn't always tell the thread that watches.
        for minutes in (0, 361):
            said = self.remind(minutes=minutes, failed=1, run="https://example.com/run")
            self.assertIn("https://example.com/run", said)
            self.assertNotIn("@gus", said)
        self.assertIsNone(self.remind(minutes=359, failed=1, run="https://example.com/run", said=1))
        self.assertIn("@gus", self.remind(minutes=361, failed=1, run="https://example.com/run", said=1))

    def test_the_agent_gets_an_hour_and_six_more_after_the_reminder(self):
        self.assertIsNotNone(self.remind(minutes=61))
        # Longer than the plan's five-hour limit, because an agent that waits for it goes on by itself.
        self.assertIsNone(self.remind(minutes=359, said=1))
        self.assertIsNotNone(self.remind(minutes=361, said=1))

    def test_a_new_version_starts_over(self):
        self.assertIn("If you wrote this", self.remind(said=1, about="old"))

    def test_nobody_is_told_while_it_moves_or_waits_for_github_or_gus(self):
        self.assertIsNone(self.remind(minutes=59))
        for state in ("waiting", "ask"):
            self.assertIsNone(self.remind(state))

    def test_a_reminder_someone_else_wrote_does_not_count(self):
        self.assertIn("If you wrote this", self.remind(said=1, author="someone"))

    def test_tests_that_keep_failing_get_a_fresh_agent_and_then_gus_without_waiting(self):
        self.assertNotIn("fresh thread", self.remind(minutes=0, failed=decide.FRESH_AGENT - 1, run="x"))
        fresh = self.remind(minutes=0, failed=decide.FRESH_AGENT, run="x")
        self.assertIn("fresh thread", fresh)
        self.assertNotIn("@gus", fresh)
        self.assertIn("@gus", self.remind(minutes=0, failed=decide.ASK_GUS, run="x"))
        self.assertIsNone(self.remind(failed=decide.ASK_GUS, said=1))  # It's Gus's turn.


class Conflict(unittest.TestCase):
    def conflict(self, mergeable=False, *said):
        pull = {"head": {"sha": HEAD}, "base": {"ref": "main"}, "mergeable": mergeable}
        return waiting.conflict(pull, [{"user": {"login": author}, "body": body} for author, body in said])

    def test_each_version_hears_about_its_conflict_once(self):
        text = self.conflict()
        self.assertIn("conflict with `main`", text)
        self.assertIsNone(self.conflict(False, (decide.BOT, text)))
        self.assertIsNotNone(self.conflict(False, (decide.BOT, text.replace(HEAD, "old")), ("someone", text)))

    def test_only_a_known_conflict_is_one(self):
        self.assertIsNone(self.conflict(True))
        self.assertIsNone(self.conflict(None))

    def test_a_failed_update_says_it_too(self):
        github = mock.Mock(**{"call.side_effect": HTTPError("", 422, "no", {}, None), "get.return_value": {"head": {"sha": HEAD}}})
        with mock.patch.object(waiting.github, "comment") as comment:
            waiting.update(github, "me/app", {"number": 4, "head": {"sha": HEAD, "ref": "work"}, "base": {"ref": "main"}})
        self.assertIsNone(self.conflict(False, (decide.BOT, comment.call_args.args[2])))

    def test_it_waits_until_github_knows_whether_there_is_one(self):
        # GitHub works it out only once someone asks, for example after a merge.
        answers = iter([None, None, False, "never asked"])
        with mock.patch.object(waiting.github, "get", lambda path: {"state": "open", "mergeable": next(answers)}), \
                mock.patch.object(waiting.time, "sleep") as sleep:
            self.assertIs(waiting.read_pull("me/app", 4)["mergeable"], False)
        self.assertEqual(sleep.call_count, 2)

    def test_it_does_not_wait_forever_or_for_a_closed_pull_request(self):
        for state, most in (("open", 10), ("closed", 0)):
            with mock.patch.object(waiting.github, "get", lambda path: {"state": state, "mergeable": None}), \
                    mock.patch.object(waiting.time, "sleep") as sleep:
                self.assertIsNone(waiting.read_pull("me/app", 4)["mergeable"])
            self.assertLessEqual(sleep.call_count, most)


class Main(unittest.TestCase):
    """The whole script, against a small stand-in for GitHub."""

    def run_main(self, *words, own="0", state="waiting", tests="success", review_running=None, review="in_progress", failed=(), minutes=0,
                 pulls=(1, 2), found=(), recent=(), comments=(), mergeable=(True,), behind=0):
        mergeable = list(mergeable)  # what GitHub answers, one after another
        def updated(number):
            return (datetime.now(timezone.utc) - timedelta(minutes=0 if number in recent else minutes)).isoformat()

        def pull(number):
            return {"number": number, "state": "open" if number in pulls else "closed", "title": "", "body": "", "mergeable": mergeable.pop(0) if mergeable[1:] else mergeable[0], "updated_at": updated(number), "base": {"ref": "main"},
                    "head": {"ref": f"work{number}", "sha": HEAD, "repo": {"full_name": "me/app"}}}
        test_run = {"path": waiting.start.CI, "event": "pull_request", "head_repository": {"full_name": "me/app"}, "status": "completed",
                    "conclusion": tests, "html_url": "the test run", "run_number": 1, "run_started_at": "1", "head_sha": HEAD}
        reviews = [{"id": 5, "status": review, "display_title": f"Review work{review_running}"}] if review_running else []

        def get(path):
            path = path.removeprefix("repos/me/app/")
            if path.startswith("pulls/"):
                return pull(int(path.removeprefix("pulls/")))
            if path.startswith("compare/"):
                return {"behind_by": behind}
            if waiting.REVIEW in path:
                return {"workflow_runs": reviews}
            return {"workflow_runs": [test_run] if "head_sha=" in path else [run(commit, "failure") for commit in failed]}

        def pages(path):
            if "/comments" in path:
                return [{"user": {"login": decide.BOT}, "body": decide.write_record(record(state))}, *comments]
            if "/pulls" in path:
                return [pull(number) for number in (1, 2) if number in pulls or "state=all" in path]
            return [{"number": number, "state": "open", "labels": [], "milestone": {"number": 1},
                     "updated_at": updated(number)} for number in found] if "/issues?" in path else []
        with mock.patch.multiple(waiting.github, get=get, pages=pages, call=mock.DEFAULT, comment=mock.DEFAULT) as github, mock.patch.object(waiting.time, "sleep"), \
                mock.patch.dict("os.environ", REPOSITORY="me/app", GITHUB_RUN_ID=own), contextlib.redirect_stdout(io.StringIO()):
            self.assertFalse(waiting.main(*words))
        self.calls = [call.args[1].removeprefix("repos/me/app/") for call in github["call"].call_args_list]
        return [call.args[2].get("inputs", {}).get("branch") for call in github["call"].call_args_list], github["comment"].call_args_list

    def test_it_tries_every_pull_request_again_or_only_the_one_it_was_given(self):
        self.assertEqual(self.run_main()[0], ["work1", "work2"])
        self.assertEqual(self.run_main("2")[0], ["work2"])

    def test_the_review_that_calls_it_does_not_count_as_still_running(self):
        self.assertEqual(self.run_main("2", review_running=2)[0], [])
        self.assertEqual(self.run_main("2", review_running=2, own="5")[0], ["work2"])

    def test_gus_is_told_on_the_first_ready_issue_when_nothing_moves(self):
        said = self.run_main(pulls=[], minutes=361, found=[7, 8])[1]
        self.assertEqual([call.args[1] for call in said], [7])
        self.assertIn("@me", said[0].args[2])
        for other in ({"minutes": 359}, {"found": []}, {"pulls": [2], "state": "ask"}, {"recent": [1]}, {"recent": [8]}):
            self.assertEqual(self.run_main(**{"pulls": [], "minutes": 361, "found": [7, 8], **other})[1], [], other)

    def test_gus_is_told_once_until_something_merges_again(self):
        def said(minutes, author=decide.BOT):
            told = {"user": {"login": author}, "body": waiting.STANDSTILL,
                    "created_at": (datetime.now(timezone.utc) - timedelta(minutes=minutes)).isoformat()}
            return len(self.run_main(pulls=[], minutes=400, found=[7], comments=[told])[1])
        self.assertEqual(said(395), 0)
        self.assertEqual(said(405), 1)
        self.assertEqual(said(395, "someone"), 1)

    def test_failing_tests_are_reported_while_an_old_question_to_gus_is_open(self):
        # The review that asked Gus stays open until the button is pressed.
        started, said = self.run_main("2", state="ask", tests="failure", review_running=2, review="waiting", failed="abcde")
        self.assertEqual((started, len(said)), ([], 1))
        self.assertIn("@me", said[0].args[2])

    def test_failed_tests_and_a_conflict_are_said_right_away(self):
        said = self.run_main("2", state="blocked", tests="failure", failed=[HEAD], mergeable=[None, False])[1]
        self.assertEqual([("conflict" in call.args[2], "the test run" in call.args[2]) for call in said], [(True, False), (False, True)])

    def test_a_test_run_that_was_stopped_did_not_fail(self):
        self.assertEqual(self.run_main("2", state="blocked", tests="cancelled", failed=["old"])[1], [])

    def test_a_passed_change_with_a_conflict_is_not_updated(self):
        self.assertEqual(len(self.run_main("2", state="pass", behind=1, mergeable=[False])[1]), 1)
        self.assertEqual(self.calls, [])

    def test_a_question_to_gus_starts_nothing(self):
        self.assertEqual(self.run_main("2", state="ask", review_running=2, review="waiting"), ([], []))


if __name__ == "__main__":
    unittest.main()
