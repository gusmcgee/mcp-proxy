import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1]))
import decide
import start

CI = ".github/workflows/ci.yml"


def verdict(blocked=(), ask=(), reviewers=("code",)):
    return {"blocked": list(blocked), "ask": list(ask), "reviewers": list(reviewers)}


class Decide(unittest.TestCase):
    def test_nothing_wrong_passes(self):
        self.assertEqual(decide.decide(verdict())["state"], "pass")

    def test_something_to_ask_asks(self):
        decision = decide.decide(verdict(ask=["It changes CLAUDE.md."]))
        self.assertEqual((decision["state"], decision["reasons"]), ("ask", ["It changes CLAUDE.md."]))

    def test_blocked_wins_over_asking(self):
        decision = decide.decide(verdict(blocked=["Too big."], ask=["It changes CLAUDE.md."]))
        self.assertEqual((decision["state"], decision["reasons"]), ("blocked", ["Too big."]))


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
    def test_says_what_and_why_and_carries_its_record(self):
        decision = {"state": "blocked", "reasons": ["Too big."]}
        text = decide.comment(decision, {"commit": "abcdef1234", "branch": "b", "patch": "p"})
        self.assertIn("Would block", text)
        self.assertIn("- Too big.", text)
        self.assertIn("abcdef1", text)
        records = decide.read_records([{"user": {"login": "github-actions[bot]"}, "body": text}])
        self.assertEqual(records, [{"state": "blocked", "commit": "abcdef1234", "patch": "p"}])


class NoGate(unittest.TestCase):
    def test_a_first_job_that_left_nothing_behind_never_passes(self):
        gate = decide.read_gate("/nowhere/gate.json", "abc", "https://example.com/run")
        decision = decide.decide(gate["verdict"])
        self.assertEqual(decision["state"], "broken")
        self.assertIn("https://example.com/run", decide.comment(decision, gate))


class Find(unittest.TestCase):
    """Which pull request to judge. Only GitHub's own records decide."""

    def setUp(self):
        self.pull = {"number": 4, "body": "Part of #7", "head": {"sha": "abc", "ref": "work"}, "base": {"ref": "main", "sha": "000"}}
        self.run = {"path": CI, "event": "pull_request", "status": "completed", "conclusion": "success",
                    "head_repository": {"full_name": "me/app"}, "created_at": "2026-01-01T00:00:00Z"}
        self.pulls, self.runs, self.asked = [self.pull], [self.run], []

    def get(self, path):
        self.asked.append(path)
        return {"workflow_runs": self.runs} if "/actions/runs" in path else self.pulls

    def find(self):
        return start.find(self.get, "me/app", "work")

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
        self.runs = [self.run, {**self.run, "conclusion": "failure", "created_at": "2026-01-02T00:00:00Z"}]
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
