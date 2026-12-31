import io
import json
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import github
import start

RUN = {
    "path": ".github/workflows/ci.yml",
    "event": "pull_request",
    "status": "completed",
    "conclusion": "success",
    "html_url": "the run",
    "head_repository": {"full_name": "me/app"},
    "run_number": 8,
    "run_started_at": "2026-01-01T00:00:00Z",
}


class Tests(unittest.TestCase):
    def newest(self, *runs):
        with mock.patch.object(github, "get", return_value={"workflow_runs": list(runs)}) as get:
            found = github.newest_tests("me/app", "abc")
        self.assertIn("head_sha=abc", get.call_args.args[0])
        return found and found["conclusion"]

    def test_the_newest_run_counts(self):
        later = {**RUN, "conclusion": "failure", "run_started_at": "2026-01-02T00:00:00Z"}
        self.assertEqual(self.newest(RUN, later), "failure")

    def test_one_that_was_started_again_keeps_its_number_and_counts_by_its_new_time(self):
        again = {**RUN, "conclusion": "failure", "run_number": 7, "run_started_at": "2026-01-02T00:00:00Z"}
        self.assertEqual(self.newest(RUN, again), "failure")

    def test_only_githubs_own_record_of_a_run_is_read_and_nothing_the_run_wrote(self):
        with (
            mock.patch.object(
                github.urllib.request,
                "urlopen",
                side_effect=lambda *_, **__: io.BytesIO(json.dumps({"workflow_runs": [RUN]}).encode()),
            ) as urlopen,
            mock.patch.dict("os.environ", GH_TOKEN="t", GITHUB_API_URL="https://github.test"),
        ):
            github.newest_tests("me/app", "abc")
        self.assertEqual(
            [call.args[0].full_url for call in urlopen.call_args_list],
            ["https://github.test/repos/me/app/actions/runs?head_sha=abc&per_page=100"],
        )

    def test_of_two_runs_from_the_same_second_the_higher_number_counts(self):
        stopped = {**RUN, "conclusion": "cancelled"}
        for order in (1, -1):
            self.assertEqual(self.newest(*[{**stopped, "run_number": 7}, RUN][::order]), "success")
            self.assertEqual(self.newest(*[RUN, {**stopped, "run_number": 9}][::order]), "cancelled")

    def test_one_started_by_hand_lacks_what_was_merged_so_it_replaces_nothing(self):
        by_hand = {**RUN, "event": "workflow_dispatch", "run_started_at": "2026-01-02T00:00:00Z"}
        self.assertEqual(self.newest({**RUN, "conclusion": "failure"}, by_hand), "failure")
        self.assertEqual(self.newest({**RUN, "conclusion": "action_required"}, by_hand), "success")

    def test_what_never_ran_or_is_someone_elses_does_not_count(self):
        for change in [
            {"conclusion": "action_required"},
            {"path": ".github/workflows/fake.yml"},
            {"event": "push"},
            {"head_repository": {"full_name": "stranger/app"}},
            {"head_repository": None},
        ]:
            self.assertIsNone(self.newest({**RUN, **change}), change)


class Find(unittest.TestCase):
    def test_it_takes_exactly_one_pull_request_and_never_looks_up_a_copys_branch(self):
        for pulls, found in [([{"number": 4}], {"number": 4}), ([], None), ([{"number": 4}, {"number": 5}], None)]:
            get = mock.Mock(return_value=pulls)
            self.assertEqual(start.find(get, "me/app", "work"), found)
            self.assertIn("head=me%3Awork", get.call_args_list[0].args[0])
            self.assertIn(
                "base=main",
                get.call_args_list[0].args[0],
                "one into another branch would count for `main` once its target changes",
            )

    def test_an_issue_that_only_a_commit_closes_is_read_too(self):
        asked = []
        with mock.patch.object(start.rules, "git", return_value="Tidy up\n\nCloses #8\n"):
            start.read_issues(lambda path: asked.append(path), "me/app", "Part of #7", "base", "head")
        self.assertEqual(asked, ["repos/me/app/issues/7", "repos/me/app/issues/8"])

    def test_only_open_issues_have_text(self):
        found = {
            "repos/me/app/issues/1": {"state": "open", "body": "text"},
            "repos/me/app/issues/2": {"state": "closed", "body": "text"},
            "repos/me/app/issues/3": {"state": "open", "body": "text", "pull_request": {}},
            "repos/me/app/issues/4": None,
            "repos/me/app/issues/5": {"state": "open", "body": None},
        }
        with mock.patch.object(start.rules, "git", return_value=""):
            issues = start.read_issues(
                found.get, "me/app", " ".join(f"Part of #{number}" for number in range(1, 6)), "base", "head"
            )
        self.assertEqual(issues, {1: "text", 2: None, 3: None, 4: None, 5: ""})

    def test_only_the_bots_newest_block_is_handed_to_the_reviewers(self):
        def by(login, body):
            return {"user": {"login": login}, "body": body}

        bot = "github-actions[bot]"
        said = [
            by(bot, "**Blocked** one"),
            by(bot, "**Blocked** two"),
            by(bot, "**Passed**"),
            by("stranger", "**Blocked** three"),
        ]
        self.assertEqual(start.last_findings(said), "**Blocked** two")
        self.assertEqual(start.last_findings(said[2:]), "")


class TakeBack(unittest.TestCase):
    def test_a_pass_ends_when_the_tests_start(self):
        for pull, calls in [
            (
                {"head": {"sha": "abc"}, "base": {"ref": "main"}},
                [mock.call("me/app", "abc", "Waits for the tests", "run")],
            ),
            (None, []),
        ]:
            with (
                mock.patch.object(start, "find", return_value=pull),
                mock.patch.object(start.decide, "set_status") as status,
                mock.patch.dict("os.environ", REPOSITORY="me/app", BRANCH="work", RUN="run"),
            ):
                start.take_back()
            self.assertEqual(status.call_args_list, calls)


class Main(unittest.TestCase):
    def judge(self, tests=RUN, blocked=(), body="Part of #7", lost=(), comments=()):
        pull, self.done = (
            {"number": 4, "title": "Closes #8", "body": body, "head": {"sha": "abc"}, "base": {"ref": "main"}},
            [],
        )
        change = mock.Mock(new_list=["examples::later"])
        verdict = {"blocked": list(blocked), "ask": [], "tests": [*lost], "reviewers": ["code"]}
        environment = {"REPOSITORY": "me/app", "BRANCH": "work", "RUN": "this run"}

        def did(name, result=None):
            return lambda *arguments, **_: self.done.append((name, *arguments)) or result

        with (
            mock.patch.object(start, "find", return_value=pull),
            mock.patch.object(github, "newest_tests", return_value=tests),
            mock.patch.object(start.decide, "set_status", did("status")),
            mock.patch.object(github, "output", did("output")),
            mock.patch.object(start.rules, "git", did("git")),
            mock.patch.object(start.rules, "merge_base", return_value="000"),
            mock.patch.object(start, "read_issues", return_value={}) as self.read,
            mock.patch.object(start.rules, "load", return_value=change) as self.load,
            mock.patch.object(start.rules, "judge", return_value=verdict),
            mock.patch.object(github, "pages", return_value=list(comments)),
            mock.patch.dict("os.environ", environment),
        ):
            start.main()
        return {name: value for what, name, value in (step for step in self.done if step[0] == "output")}

    def test_an_old_pass_ends_before_anything_else(self):
        found = self.judge()
        self.assertEqual(self.done[0], ("status", "me/app", "abc", "Claude is reviewing", "this run"))
        self.assertEqual(start.decide.STATUS["Claude is reviewing"], "pending")
        self.assertEqual(start.decide.STATUS["Waits for the tests"], "pending")
        self.assertEqual((found["pull"], found["commit"], found["reviewers"]), (4, "abc", ["code"]))
        self.assertEqual(found["gate"]["unbuilt"], ["examples::later"])
        json.dumps(found["gate"])

    def test_the_title_counts_too_because_github_can_make_it_the_message_of_the_merge(self):
        self.judge()
        self.assertEqual(self.read.call_args.args[2], "Closes #8\n\nPart of #7")
        self.assertEqual(self.load.call_args.args[4], "Closes #8\n\nPart of #7")

    def test_nothing_happens_until_the_newest_tests_have_ended(self):
        for tests in (None, {**RUN, "status": "in_progress", "conclusion": None}, {**RUN, "conclusion": "cancelled"}):
            self.assertEqual((self.judge(tests), self.done), ({}, []))

    def test_failed_tests_block_and_name_their_run(self):
        for ending in ("failure", "timed_out", "startup_failure"):
            found = self.judge({**RUN, "conclusion": ending})
            self.assertIn("the run", found["gate"]["verdict"]["blocked"][0])
            self.assertEqual(found["reviewers"], [])

    def test_what_is_handed_on_fits_in_one_linux_setting(self):
        found = self.judge(body="\U0001f600" * 60000, lost=["`talk` lost a check."] * 9000)
        self.assertLess(len(json.dumps(found["gate"])), 120_000)

    def test_an_earlier_review_is_handed_on_and_skips_no_reviewer(self):
        found = self.judge(comments=[{"user": {"login": start.decide.BOT}, "body": "**Blocked** Calls get lost"}])
        self.assertEqual((found["gate"]["earlier"], found["reviewers"]), ("**Blocked** Calls get lost", ["code"]))

    def test_a_blocked_change_gets_no_reviewers(self):
        self.assertEqual(self.judge(blocked=["Too big."])["reviewers"], [])


if __name__ == "__main__":
    unittest.main()
