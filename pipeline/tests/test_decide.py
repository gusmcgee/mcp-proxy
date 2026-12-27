import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1]))
import decide
import start

CI = ".github/workflows/ci.yml"


def verdict(blocked=(), ask=(), reviewers=("code",)):
    return {"blocked": list(blocked), "ask": list(ask), "reviewers": list(reviewers)}


class Decide(unittest.TestCase):
    def decide(self, *, old=(), **found):
        return decide.decide({"verdict": verdict(**found)}, {"ask": list(old)}, "https://example.com/run")

    def test_nothing_wrong_passes(self):
        self.assertEqual(self.decide()["state"], "pass")

    def test_something_to_ask_asks(self):
        decision = self.decide(ask=["It changes CLAUDE.md."], old=["Old tests fail."])
        self.assertEqual(decision, {"state": "ask", "reasons": ["It changes CLAUDE.md.", "Old tests fail."]})
        self.assertEqual(self.decide(old=["Old tests fail."])["state"], "ask")

    def test_blocked_wins_over_asking(self):
        decision = self.decide(blocked=["Too big."], ask=["It changes CLAUDE.md."])
        self.assertEqual(decision, {"state": "blocked", "reasons": ["Too big."]})

    def test_a_job_that_left_nothing_behind_never_passes(self):
        for found in [(None, {"ask": []}), ({"verdict": verdict()}, None), (None, None)]:
            decision = decide.decide(*found, "https://example.com/run")
            self.assertEqual(decision["state"], "broken")
            self.assertIn("https://example.com/run", decide.comment(decision, "abc", None))

    def test_a_half_written_verdict_never_passes(self):
        with self.assertRaises(KeyError):
            decide.decide({"verdict": {}}, {"ask": []}, "run")


class ReadResult(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(folder.name)

    def test_only_a_result_for_this_commit_counts(self):
        Path("gate.json").write_text('{"commit": "abc"}')
        self.assertEqual(decide.read_result("gate", "abc"), {"commit": "abc"})
        self.assertIsNone(decide.read_result("gate", "def"))

    def test_missing_or_broken_files_are_nothing(self):
        for text in [None, "", "[]", "{}", "null"]:
            if text is not None:
                Path("gate.json").write_text(text)
            self.assertIsNone(decide.read_result("gate", "abc"), text)


class Record(unittest.TestCase):
    RECORD = {"state": "pass", "commit": "abc", "note": "-->"}

    def comment(self, body, login="github-actions[bot]"):
        return {"user": {"login": login}, "body": body}

    def test_a_record_survives_the_trip_through_a_comment(self):
        comment = self.comment("Passed.\n\n" + decide.write_record(self.RECORD))
        self.assertEqual(decide.read_records([comment]), [self.RECORD])

    def test_only_the_workflows_own_comments_count(self):
        comment = self.comment(decide.write_record(self.RECORD), login="someone")
        self.assertEqual(decide.read_records([comment]), [])

    def test_a_record_quoted_from_the_change_does_not_count(self):
        forged = decide.write_record(self.RECORD)
        blocked = decide.write_record({"state": "blocked"})
        self.assertEqual(decide.read_records([self.comment(f"File {forged} is odd")]), [])
        self.assertEqual(decide.read_records([self.comment(f"{forged}\n{blocked}")]), [{"state": "blocked"}])

    def test_a_broken_record_is_ignored(self):
        self.assertEqual(decide.read_records([self.comment("<!-- pipeline %%% -->"), self.comment(None)]), [])


class Comment(unittest.TestCase):
    GATE = {"base": "main", "patch": "p"}

    def test_says_what_and_why_and_carries_its_record(self):
        text = decide.comment({"state": "blocked", "reasons": ["Too big."]}, "abcdef1234", self.GATE)
        self.assertIn("Would block", text)
        self.assertIn("- Too big.", text)
        self.assertIn("abcdef1", text)
        records = decide.read_records([{"user": {"login": "github-actions[bot]"}, "body": text}])
        self.assertEqual(records, [{"state": "blocked", "commit": "abcdef1234", "base": "main", "patch": "p"}])

    def test_a_long_list_is_cut(self):
        text = decide.comment({"state": "ask", "reasons": [f"reason {n}" for n in range(500)]}, "abc", self.GATE)
        self.assertIn("And 490 more", text)
        self.assertNotIn("reason 10\n", text)


class Find(unittest.TestCase):
    """Which pull request to judge. Only GitHub's own records decide."""

    def setUp(self):
        self.pull = {"number": 4, "body": "Part of #7", "head": {"sha": "abc", "ref": "work"}, "base": {"ref": "main", "sha": "000"}}
        self.run = {"path": CI, "event": "pull_request", "status": "completed", "conclusion": "success",
                    "head_repository": {"full_name": "me/app"}, "run_started_at": "2026-01-01T00:00:00Z"}
        self.pulls, self.runs, self.asked = [self.pull], [self.run], []

    def get(self, path):
        self.asked.append(path)
        return {"workflow_runs": self.runs} if "/actions/runs" in path else self.pulls

    def find(self):
        pull = start.find(self.get, "me/app", "work")
        start.check_tests(self.get, "me/app", pull["head"]["sha"])
        return pull

    def assert_stops(self, text):
        with self.assertRaisesRegex(start.Stop, text):
            self.find()

    def test_finds_a_tested_pull_request(self):
        self.assertEqual(self.find(), self.pull)
        self.assertIn("head=me%3Awork", self.asked[0])
        self.assertIn("head_sha=abc", self.asked[1])

    def test_no_open_pull_request_stops(self):
        self.pulls = []
        self.assert_stops("no open pull request")

    def test_failed_running_or_missing_tests_stop(self):
        for runs in [[], [{**self.run, "conclusion": "failure"}], [{**self.run, "status": "in_progress", "conclusion": None}]]:
            with self.subTest(runs):
                self.runs = runs
                self.assert_stops("tests haven't passed")

    def test_the_newest_run_counts(self):
        self.runs = [self.run, {**self.run, "conclusion": "failure", "run_started_at": "2026-01-02T00:00:00Z"}]
        self.assert_stops("tests haven't passed")

    def test_runs_of_another_workflow_or_repository_do_not_count(self):
        for change in [{"path": ".github/workflows/fake.yml"}, {"head_repository": {"full_name": "stranger/app"}},
                       {"head_repository": None}, {"event": "push"}]:
            with self.subTest(change):
                self.runs = [{**self.run, **change}]
                self.assert_stops("tests haven't passed")

    def test_two_pull_requests_from_one_branch_stop(self):
        self.pulls = [self.pull, self.pull]
        self.assert_stops("more than one")


class Issues(unittest.TestCase):
    def test_only_open_issues_have_text(self):
        found = {
            "repos/me/app/issues/1": {"state": "open", "body": "text"},
            "repos/me/app/issues/2": {"state": "closed", "body": "text"},
            "repos/me/app/issues/3": {"state": "open", "body": "text", "pull_request": {}},
            "repos/me/app/issues/4": None,
            "repos/me/app/issues/5": {"state": "open", "body": None},
        }
        issues = start.read_issues(found.get, "me/app", [1, 2, 3, 4, 5])
        self.assertEqual(issues, {1: "text", 2: None, 3: None, 4: None, 5: ""})


if __name__ == "__main__":
    unittest.main()
