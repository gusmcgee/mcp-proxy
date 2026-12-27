import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1]))
import decide
import start

CI = ".github/workflows/ci.yml"


RUN = "https://example.com/run"


def finding(title="Too many words", kind="rust", reviewer="code", **more):
    return {"title": title, "why": "Because.", "file": "a.rs", "line_text": "x();", "rule": "",
            "test": {"kind": kind, "name": "finds_it", "code": "#[test] fn finds_it() {}"}, "reviewer": reviewer, **more}


def proof(proven=True, **more):
    return {"finding": finding(**more), "proven": proven, "how": "test", "output": "left: 1", "before": "passes"}


def gate(blocked=(), ask=(), reviewers=("code",), **more):
    return {"verdict": {"blocked": list(blocked), "ask": list(ask), "reviewers": list(reviewers)},
            "base": "main", "patch": "p", "history": [], "open": [], "approved": [], **more}


class Decide(unittest.TestCase):
    def decide(self, the_gate=None, **found):
        everything = {
            "old-tests": {"ask": []}, "review-code": {"status": "done"}, "review-security": None, "review-validator": None,
            "proofs": {"proofs": []}, "confirmed": None, **{name.replace("_", "-"): value for name, value in found.items()},
        }
        return decide.decide(the_gate or gate(), everything, RUN)

    def test_nothing_found_passes(self):
        self.assertEqual(self.decide()["state"], "pass")

    def test_something_to_ask_asks(self):
        decision = self.decide(gate(ask=["It changes CLAUDE.md."]), old_tests={"ask": ["Old tests fail."]})
        self.assertEqual((decision["state"], decision["reasons"]), ("ask", ["It changes CLAUDE.md.", "Old tests fail."]))

    def test_what_gus_approved_is_not_asked_again_but_new_things_are(self):
        the_gate = gate(ask=["A.", "B."], approved=["A."])
        self.assertEqual(self.decide(the_gate)["reasons"], ["B."])
        self.assertEqual(self.decide(gate(ask=["A."], approved=["A."]))["state"], "pass")

    def test_a_broken_rule_blocks_without_a_review(self):
        decision = decide.decide(gate(blocked=["Too big."], ask=["x"]), dict.fromkeys(["old-tests", "review-code"]), RUN)
        self.assertEqual((decision["state"], decision["reasons"]), ("blocked", ["Too big."]))

    def test_a_proven_and_wanted_finding_blocks(self):
        decision = self.decide(proofs={"proofs": [proof()]}, confirmed={"status": "done", "answers": [{"number": 0, "wanted": True, "why": "y"}]})
        self.assertEqual((decision["state"], decision["findings"][0]["title"]), ("blocked", "Too many words"))

    def test_an_unproven_or_unwanted_finding_is_a_remark(self):
        decision = self.decide(proofs={"proofs": [proof(False)]})
        self.assertEqual((decision["state"], decision["remarks"][0]["note"]), ("pass", "Not proven."))
        decision = self.decide(proofs={"proofs": [proof()]}, confirmed={"status": "done", "answers": [{"number": 0, "wanted": False, "why": "No."}]})
        self.assertEqual((decision["state"], decision["remarks"][0]["note"]), ("pass", "No."))

    def test_an_earlier_finding_blocks_until_its_proof_is_gone(self):
        self.assertEqual(self.decide(proofs={"proofs": [proof(reviewer="earlier")]})["state"], "blocked")
        self.assertEqual(self.decide(proofs={"proofs": [proof(False, reviewer="earlier")]})["state"], "pass")

    def test_a_step_that_left_nothing_behind_or_crashed_never_passes(self):
        crashed = {"status": "crashed"}
        for found in [{"old_tests": None}, {"review_code": None}, {"review_code": crashed}, {"proofs": None},
                      {"proofs": {"proofs": [proof()]}}, {"proofs": {"proofs": [proof()]}, "confirmed": crashed}]:
            with self.subTest(found):
                self.assertEqual(self.decide(**found)["state"], "broken")
        self.assertEqual(self.decide(gate(reviewers=["code", "security"]))["state"], "broken")
        self.assertEqual(decide.decide(None, {}, RUN)["state"], "broken")

    def test_a_used_up_plan_waits(self):
        limit = {"status": "limit"}
        self.assertEqual(self.decide(review_code=limit)["state"], "waiting")
        self.assertEqual(self.decide(proofs={"proofs": [proof()]}, confirmed=limit)["state"], "waiting")

    def test_a_reviewed_change_needs_no_second_review(self):
        self.assertEqual(self.decide(gate(reviewers=[]), review_code=None, proofs=None)["state"], "pass")

    def test_half_written_results_never_pass(self):
        for the_gate in [{**gate(), "verdict": {}}, {"open": []}]:
            with self.assertRaises(KeyError):
                self.decide(the_gate)


class Rounds(unittest.TestCase):
    def count(self, *states):
        history = [{"state": state, "commit": commit} for state, commit in states]
        return decide.round_number(history, "now")

    def test_counts_blocked_versions_since_the_last_pass(self):
        self.assertEqual(self.count(), 1)
        self.assertEqual(self.count(("blocked", "a"), ("blocked", "b")), 3)
        self.assertEqual(self.count(("blocked", "a"), ("pass", "b"), ("blocked", "c")), 2)

    def test_waiting_crashes_and_repeats_are_not_rounds(self):
        self.assertEqual(self.count(("blocked", "a"), ("blocked", "a"), ("waiting", "b"), ("broken", "c"), ("blocked", "now")), 2)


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
    def write(self, state, the_gate=None, **more):
        decision = {"state": state, "reasons": [], "findings": [], "remarks": [], **more}
        text = decide.comment(decision, "abcdef1234", gate() if the_gate is None else the_gate, RUN)
        return text, decide.read_records([{"user": {"login": "github-actions[bot]"}, "body": text}])[0]

    def test_a_blocked_change_says_why_and_shows_the_test(self):
        text, record = self.write("blocked", findings=[finding(output="left: 1")])
        for part in ["Blocked", "abcdef1", "Too many words", "fn finds_it", "left: 1", "round 1"]:
            self.assertIn(part, text)
        self.assertEqual(record["open"][0]["title"], "Too many words")
        self.assertEqual((record["base"], record["patch"], record["commit"]), ("main", "p", "abcdef1234"))

    def test_open_findings_survive_a_crash_and_a_broken_rule_but_not_a_pass(self):
        the_gate = gate(open=[finding()])
        for state, left in [("broken", 1), ("waiting", 1), ("blocked", 1), ("pass", 0), ("ask", 0)]:
            self.assertEqual(len(self.write(state, the_gate)[1]["open"]), left, state)

    def test_repeated_blocks_ask_for_a_fresh_agent_and_then_for_gus(self):
        def after(count):
            return self.write("blocked", gate(history=[{"state": "blocked", "commit": str(n)} for n in range(count)]), reasons=["x"])[0]
        self.assertNotIn("fresh thread", after(1))
        self.assertIn("fresh thread", after(2))
        self.assertIn("ask Gus one plain question", after(4))

    def test_a_question_remembers_what_was_asked(self):
        text, record = self.write("ask", gate(approved=["A."]), reasons=["B."])
        self.assertIn("Review deployments", text)
        self.assertEqual(record["approved"], ["A.", "B."])

    def test_words_from_the_change_can_not_notify_or_add_markup(self):
        text, _ = self.write("blocked", findings=[finding("@someone <img src=x>\n# Hi", output="````\n@else")])
        self.assertNotIn("@someone", text)
        self.assertNotIn("<img", text)
        self.assertIn("`````\n", text)

    def test_everything_fits_in_one_comment(self):
        long = finding("t" * 300, output="o" * 9000)
        long["test"] = {"kind": "rust", "name": "x", "code": "c" * 20000}
        text, _ = self.write("blocked", findings=[long] * 10, remarks=[{**long, "note": "n" * 5000}] * 10)
        self.assertLess(len(text), 65536)
        text, _ = self.write("ask", reasons=["reason"] * 500)
        self.assertIn("And 490 more", text)

    def test_a_first_step_that_left_nothing_behind_still_gets_a_comment(self):
        text = decide.comment(decide.decide(None, {}, RUN), "abc", None, RUN)
        self.assertIn(RUN, text)


class CarryOver(unittest.TestCase):
    PASS = {"state": "pass", "patch": "p", "base": "main", "approved": ["A."], "open": []}

    def test_the_same_change_keeps_its_review_and_answer(self):
        self.assertEqual(start.carry_over([self.PASS], "p", "main"), {"reviewed": True, "approved": ["A."], "open": []})

    def test_a_different_change_target_or_empty_change_does_not(self):
        for patch, base in [("q", "main"), ("p", "other"), ("", "main")]:
            found = start.carry_over([{**self.PASS, "patch": patch and "p"}], patch, base)
            self.assertEqual((found["reviewed"], found["approved"]), (False, []))

    def test_an_unanswered_question_keeps_the_review_but_is_no_answer(self):
        found = start.carry_over([{**self.PASS, "state": "ask"}], "p", "main")
        self.assertEqual((found["reviewed"], found["approved"]), (True, []))

    def test_a_blocked_version_keeps_what_is_open(self):
        found = start.carry_over([self.PASS, {**self.PASS, "state": "blocked", "open": [finding()]}], "q", "main")
        self.assertEqual(len(found["open"]), 1)

    def test_a_found_bug_needs_its_test_in_the_change(self):
        self.assertEqual(start.missing_tests([finding()], {"finds_it"}), [])
        self.assertIn("finds_it", start.missing_tests([finding()], {"other"})[0])
        self.assertEqual(start.missing_tests([finding(kind="browser")], set()), [])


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
