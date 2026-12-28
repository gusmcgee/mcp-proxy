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

    def remind(self, state="blocked", minutes=61, said=0, failed=0, author=decide.BOT, about=HEAD):
        now = datetime(2026, 1, 2, tzinfo=timezone.utc)
        pull = {"number": 4, "head": {"sha": HEAD, "ref": "work"}, "updated_at": (now - timedelta(minutes=minutes)).isoformat()}
        comments = [{"user": {"login": decide.BOT}, "body": decide.write_record(record(state))}]
        comments += [{"user": {"login": author}, "body": f"x\n\n{waiting.reminder(about)}"}] * said
        return waiting.remind(pull, comments, failed, "gus", now)

    def test_a_silent_agent_is_woken_then_the_coordinator_is_asked_and_then_gus(self):
        first, second, third = (self.remind(said=said) for said in range(3))
        self.assertIn("If you wrote this", first)
        self.assertTrue(second.startswith(waiting.COORDINATOR))
        self.assertIn("#4", second)
        self.assertNotIn("@gus", first + second)
        self.assertIn("@gus", third)
        self.assertIsNone(self.remind(said=3))

    def test_the_reminder_says_where_to_look(self):
        # A script can have updated the branch after it passed. Then the last comment still says that it passed.
        self.assertIn("comment above", self.remind())
        self.assertIn("test run", self.remind(failed=1))
        self.assertNotIn("comment above", self.remind(failed=1))

    def test_the_agent_gets_half_an_hour_and_an_hour_more_after_the_reminder(self):
        self.assertIsNotNone(self.remind(minutes=31))
        self.assertIsNone(self.remind(minutes=59, said=1))
        self.assertIsNotNone(self.remind(minutes=61, said=1))

    def test_a_new_version_starts_over(self):
        self.assertIn("If you wrote this", self.remind(said=1, about="old"))

    def test_nobody_is_told_while_it_moves_or_waits_for_github_or_gus(self):
        self.assertIsNone(self.remind(minutes=29))
        for state in ("waiting", "ask"):
            self.assertIsNone(self.remind(state))

    def test_a_reminder_someone_else_wrote_does_not_count(self):
        self.assertIn("If you wrote this", self.remind(said=1, author="someone"))

    def test_tests_that_keep_failing_get_a_fresh_agent_and_then_gus_without_waiting(self):
        self.assertIsNone(self.remind(minutes=0, failed=decide.FRESH_AGENT - 1))
        fresh = self.remind(minutes=0, failed=decide.FRESH_AGENT)
        self.assertIn("fresh thread", fresh)
        self.assertNotIn("@gus", fresh)
        self.assertIn("@gus", self.remind(minutes=0, failed=decide.ASK_GUS))
        self.assertIsNone(self.remind(failed=decide.ASK_GUS, said=1))  # It's Gus's turn, so the coordinator isn't asked.


class Standstill(unittest.TestCase):
    """Nobody works on anything, although there's something to do."""
    NOW = datetime(2026, 1, 2, tzinfo=timezone.utc)

    def ago(self, minutes):
        return (self.NOW - timedelta(minutes=minutes)).isoformat()

    def say(self, minutes, *comments, last=None, what="Ready: #7"):
        return waiting.standstill(what, last or self.ago(minutes), list(comments), "gus", self.NOW)

    def comment(self, body, minutes, author=decide.BOT):
        return {"user": {"login": author}, "body": body, "created_at": self.ago(minutes)}

    def test_the_coordinator_is_asked_after_half_an_hour(self):
        self.assertIsNone(self.say(29))
        self.assertTrue(self.say(31).startswith(waiting.COORDINATOR))
        self.assertIn("Ready: #7", self.say(31))
        self.assertNotIn("@gus", self.say(31))

    def test_gus_is_told_an_hour_later_and_only_once(self):
        asked = self.say(100)
        self.assertIsNone(self.say(100, self.comment(asked, 59)))
        told = self.say(100, self.comment(asked, 61))
        self.assertIn("@gus", told)
        self.assertIsNone(self.say(200, self.comment(self.say(200), 161), self.comment(self.say(200, self.comment(self.say(200), 161)), 100)))

    def test_an_answer_keeps_gus_out_of_it(self):
        self.assertIsNone(self.say(100, self.comment(self.say(100), 61), self.comment("Waits for Gus.", 60, "me")))
        # What was said before the question is no answer.
        self.assertIn("@gus", self.say(100, self.comment("Hello.", 90, "me"), self.comment(self.say(100), 61)))

    def test_it_starts_over_when_something_moved_or_something_else_is_next(self):
        asked = self.comment(self.say(100), 61)
        for again in (self.say(40, asked), self.say(100, asked, what="Plan it")):
            self.assertTrue(again.startswith(waiting.COORDINATOR))

    def test_a_question_someone_else_wrote_does_not_count(self):
        self.assertTrue(self.say(100, self.comment(self.say(100), 61, "someone")).startswith(waiting.COORDINATOR))


class Main(unittest.TestCase):
    """The whole script, against a small stand-in for GitHub."""

    def run_main(self, *words, own="0", state="waiting", tests="success", review_running=None, review="in_progress", failed=(), minutes=0, reminded=0,
                 pulls=(1, 2), found=(), taken=(), recent=()):
        def updated(number):
            return (datetime.now(timezone.utc) - timedelta(minutes=0 if number in recent else minutes)).isoformat()

        def pull(number):
            return {"number": number, "state": "open" if number in pulls else "closed", "title": "", "body": "", "updated_at": updated(number), "base": {"ref": "main"},
                    "head": {"ref": f"work{number}", "sha": HEAD, "repo": {"full_name": "me/app"}}}
        test_run = {"path": waiting.start.CI, "event": "pull_request", "head_repository": {"full_name": "me/app"}, "status": "completed",
                    "conclusion": tests, "run_started_at": "1", "head_sha": HEAD}
        reviews = [{"id": 5, "status": review, "display_title": f"Review work{review_running}"}] if review_running else []

        def get(path):
            path = path.removeprefix("repos/me/app/")
            if path.startswith("pulls/"):
                return pull(int(path.removeprefix("pulls/")))
            if path.startswith("compare/"):
                return {"behind_by": 0}
            if waiting.REVIEW in path:
                return {"workflow_runs": reviews}
            return {"workflow_runs": [test_run] if "head_sha=" in path else [run(commit, "failure") for commit in failed]}

        def pages(path):
            if "/comments" in path:
                reminders = [{"user": {"login": decide.BOT}, "body": waiting.reminder(HEAD)}] * reminded
                return [{"user": {"login": decide.BOT}, "body": decide.write_record(record(state))}, *reminders]
            if "/pulls" in path:
                return [pull(number) for number in (1, 2, waiting.issues.MESSAGES) if number in pulls or "state=all" in path]
            step = {"number": 1, "closed_issues": 1}
            return [{"number": number, "labels": [{"name": "taken"}] if number in taken else [], "milestone": step,
                     "updated_at": updated(number)} for number in found] if "/issues?" in path else []
        with mock.patch.multiple(waiting.github, get=get, pages=pages, call=mock.DEFAULT, comment=mock.DEFAULT) as github, \
                mock.patch.dict("os.environ", REPOSITORY="me/app", GITHUB_RUN_ID=own), contextlib.redirect_stdout(io.StringIO()):
            self.assertFalse(waiting.main(*words))
        return [call.args[2]["inputs"]["branch"] for call in github["call"].call_args_list], github["comment"].call_args_list

    def test_it_tries_every_pull_request_again_or_only_the_one_it_was_given(self):
        self.assertEqual(self.run_main()[0], ["work1", "work2"])
        self.assertEqual(self.run_main("2")[0], ["work2"])

    def test_the_review_that_calls_it_does_not_count_as_still_running(self):
        self.assertEqual(self.run_main("2", review_running=2)[0], [])
        self.assertEqual(self.run_main("2", review_running=2, own="5")[0], ["work2"])

    def test_the_coordinator_is_asked_where_its_thread_can_hear_it(self):
        said = self.run_main("2", state="blocked", minutes=61, reminded=1)[1]
        self.assertEqual([call.args[1] for call in said], [2, waiting.issues.MESSAGES])
        self.assertEqual([call.args[1] for call in self.run_main("2", state="blocked", minutes=61)[1]], [2])

    def test_the_pull_request_for_messages_is_left_alone(self):
        self.assertEqual(self.run_main(state="blocked", minutes=61, pulls=[waiting.issues.MESSAGES]), ([], []))
        self.assertEqual(self.run_main(pulls=[waiting.issues.MESSAGES]), ([], []))

    def test_a_standstill_is_only_when_something_is_ready_and_nobody_works(self):
        said = self.run_main(pulls=[waiting.issues.MESSAGES], minutes=31, found=[7, 8])[1]
        self.assertEqual([call.args[1] for call in said], [waiting.issues.MESSAGES])
        self.assertIn("#7, #8", said[0].args[2])
        self.assertEqual(self.run_main(pulls=[2], state="ask", minutes=31, found=[7])[1], [])
        self.assertEqual(self.run_main(pulls=[], minutes=31, found=[7, 8], taken=[7])[1], [])
        self.assertEqual(self.run_main(pulls=[], minutes=31)[1], [])

    def test_a_standstill_counts_from_the_last_merge_or_change_to_an_issue(self):
        for number in (1, 7):
            self.assertEqual(self.run_main(pulls=[], minutes=31, found=[7, 8], recent=[number])[1], [])
        self.assertEqual(len(self.run_main(pulls=[], minutes=31, found=[7, 8], recent=[waiting.issues.MESSAGES])[1]), 1)

    def test_failing_tests_are_reported_while_an_old_question_to_gus_is_open(self):
        # The review that asked Gus stays open until the button is pressed.
        started, said = self.run_main("2", state="ask", tests="failure", review_running=2, review="waiting", failed="abcde")
        self.assertEqual((started, len(said)), ([], 1))
        self.assertIn("@me", said[0].args[2])

    def test_a_question_to_gus_starts_nothing(self):
        self.assertEqual(self.run_main("2", state="ask", review_running=2, review="waiting"), ([], []))


class CleanUp(unittest.TestCase):
    def test_only_drill_branches_whose_pull_requests_are_all_closed(self):
        pulls = [("drill/a", "closed"), ("drill/b", "open"), ("drill/b", "closed"), ("work", "closed")]
        branches = ["drill/a", "drill/b", "drill/main", "work", "main"]
        self.assertEqual(waiting.finished_drills(branches, pulls), ["drill/a"])


if __name__ == "__main__":
    unittest.main()
