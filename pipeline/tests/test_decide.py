import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import decide
import github
import start

CI = ".github/workflows/ci.yml"


RUN = "https://example.com/run"


def finding(title="Too many words", kind="rust", reviewer="code", **more):
    return {"title": title, "why": "Because.", "file": "a.rs", "line_text": "x();", "rule": "",
            "test": {"kind": kind, "name": "finds_it", "code": "#[test] fn finds_it() {}"}, "reviewer": reviewer, **more}


def proof(ask=True, missing=False, **more):
    return {"finding": finding(**more), "ask": ask, "missing": missing, "outcome": "fails" if ask else "passes", "output": "left: 1"}


def answers(*wanted):
    return {"status": "done", "answers": [{"number": number, "wanted": each, "why": "No."} for number, each in enumerate(wanted)]}


def gate(blocked=(), ask=(), reviewers=("code",), **more):
    return {"verdict": {"blocked": list(blocked), "ask": list(ask), "reviewers": list(reviewers)},
            "commit": "now", "base": "main", "patch": "p", "history": [], "open": [], "approved": [], **more}


class Decide(unittest.TestCase):
    def decide(self, the_gate=None, **found):
        everything = {
            "old-tests": {"reasons": []}, "review-code": {"status": "done"}, "review-security": None, "review-validator": None,
            "proofs": {"proofs": []}, "confirmed": None, **{name.replace("_", "-"): value for name, value in found.items()},
        }
        return decide.decide(the_gate or gate(), everything, RUN)

    def test_nothing_found_passes(self):
        self.assertEqual(self.decide()["state"], "pass")

    def test_something_to_ask_asks(self):
        decision = self.decide(gate(ask=["It changes CLAUDE.md."]))
        self.assertEqual((decision["state"], decision["reasons"]), ("ask", ["It changes CLAUDE.md."]))

    def test_a_weaker_test_goes_back_to_the_builder_with_the_reviewers_reason(self):
        found = {"proofs": [proof(kind="none", reviewer="script")]}
        self.assertEqual(self.decide(proofs=found, confirmed=answers(False))["state"], "pass")
        decision = self.decide(proofs=found, confirmed=answers(True))
        self.assertEqual((decision["state"], decision["findings"][0]["why"]), ("blocked", "No."))

    def test_what_gus_approved_is_not_asked_again_but_new_things_are(self):
        the_gate = gate(ask=["A.", "B."], approved=[decide.mark("A.")])
        self.assertEqual(self.decide(the_gate)["reasons"], ["B."])
        self.assertEqual(self.decide(gate(ask=["A."], approved=[decide.mark("A.")]))["state"], "pass")

    def test_a_broken_rule_blocks_without_a_review(self):
        decision = decide.decide(gate(blocked=["Too big."], ask=["x"]), dict.fromkeys(["old-tests", "review-code"]), RUN)
        self.assertEqual((decision["state"], decision["reasons"]), ("blocked", ["Too big."]))

    def test_a_proven_and_wanted_finding_blocks(self):
        decision = self.decide(proofs={"proofs": [proof()]}, confirmed=answers(True))
        self.assertEqual((decision["state"], decision["findings"][0]["title"]), ("blocked", "Too many words"))

    def test_an_unproven_or_unwanted_finding_is_a_remark(self):
        decision = self.decide(proofs={"proofs": [proof(False)]})
        self.assertEqual((decision["state"], decision["remarks"][0]["note"]), ("pass", "Its test passes."))
        decision = self.decide(proofs={"proofs": [proof()]}, confirmed=answers(False))
        self.assertEqual((decision["state"], decision["remarks"][0]["note"]), ("pass", "No."))

    def test_an_earlier_finding_needs_its_test_to_pass_or_a_second_opinion(self):
        earlier = {"proofs": [proof(reviewer="earlier")]}
        self.assertEqual(self.decide(proofs=earlier, confirmed=answers(True))["state"], "blocked")
        self.assertEqual(self.decide(proofs=earlier, confirmed=answers(False))["state"], "pass")
        self.assertEqual(self.decide(proofs=earlier)["state"], "broken")
        self.assertEqual(self.decide(proofs={"proofs": [proof(False, reviewer="earlier")]})["state"], "pass")

    def test_a_blocked_change_already_says_what_gus_will_be_asked(self):
        found = {"proofs": {"proofs": [proof()]}, "confirmed": answers(True)}
        decision = self.decide(gate(ask=["It changes CLAUDE.md."]), **found)
        self.assertEqual((decision["state"], decision["later"]), ("blocked", ["It changes CLAUDE.md."]))
        self.assertIn("It changes CLAUDE.md.", decide.comment(decision, "abc", gate(), RUN))

    def test_a_fixed_finding_whose_test_is_not_in_the_change_still_blocks(self):
        decision = self.decide(proofs={"proofs": [proof(False, missing=True, reviewer="earlier")]})
        self.assertEqual((decision["state"], len(decision["findings"])), ("blocked", 1))
        self.assertIn("finds_it", decision["reasons"][0])

    def test_an_app_that_does_not_start_blocks_next_to_the_other_findings(self):
        failed = {"status": "app", "log": "panicked at main.rs"}
        decision = self.decide(gate(reviewers=["code", "validator"]), review_validator=failed,
                               proofs={"proofs": [proof()]}, confirmed=answers(True))
        self.assertEqual((decision["state"], len(decision["findings"])), ("blocked", 1))
        self.assertIn("panicked", decision["app"])
        self.assertEqual(self.decide(proofs={"proofs": [], "app": "boom"})["app"], "boom")

    def test_a_change_too_long_to_read_blocks(self):
        for long in [{"review_code": {"status": "long"}}, {"proofs": {"proofs": [proof()]}, "confirmed": {"status": "long", "answers": []}}]:
            with self.subTest(long):
                decision = self.decide(**long)
                self.assertEqual(decision["state"], "blocked")
                self.assertIn("split", decision["reasons"][0].lower())

    def test_the_fifth_round_is_a_question_gus_can_answer(self):
        history = [{"state": "blocked", "commit": str(n)} for n in range(4)]
        found = {"proofs": {"proofs": [proof(reviewer="earlier")]}, "confirmed": answers(True)}
        self.assertEqual(self.decide(gate(history=history[1:]), **found)["state"], "blocked")
        decision = self.decide(gate(history=history, ask=["It changes CLAUDE.md."]), **found)
        self.assertEqual((decision["state"], len(decision["findings"])), ("ask", 1))
        self.assertEqual(len(decision["reasons"]), 2)
        # A broken rule is the author's to fix, however often.
        self.assertEqual(decide.decide(gate(blocked=["Too big."], history=history), {}, RUN)["state"], "blocked")

    def test_a_fixed_problem_is_never_a_question_to_gus(self):
        history = [{"state": "blocked", "commit": str(n)} for n in range(9)]
        fixed = proof(False, missing=True, reviewer="earlier", title="Fixed")
        decision = self.decide(gate(history=history), proofs={"proofs": [fixed]})
        self.assertEqual(decision["state"], "blocked")
        self.assertIn("finds_it", decision["reasons"][0])
        decision = self.decide(gate(history=history), proofs={"proofs": [proof(reviewer="earlier", title="Not fixed"), fixed]}, confirmed=answers(True))
        self.assertEqual((decision["state"], len(decision["reasons"])), ("ask", 1))
        self.assertIn("Not fixed", decision["reasons"][0])

    def test_a_problem_found_just_now_is_not_called_one_that_is_still_there(self):
        history = [{"state": "blocked", "commit": str(n)} for n in range(6)]
        both = {"proofs": [proof(title="Old", reviewer="earlier"), proof(title="New")]}
        self.assertEqual(self.decide(gate(history=history), proofs={"proofs": [proof()]}, confirmed=answers(True))["state"], "blocked")
        decision = self.decide(gate(history=history), proofs=both, confirmed=answers(True, True))
        self.assertEqual((decision["state"], len(decision["findings"])), ("ask", 2))
        self.assertEqual(["Old" in reason for reason in decision["reasons"]], [True])

    def test_an_app_that_never_starts_is_never_a_question_to_gus(self):
        # What needed it wasn't judged, and other findings may be missing, so there is nothing Gus could say yes to.
        the_gate = gate(ask=["A."], history=[{"state": "blocked", "commit": str(n)} for n in range(6)])
        decision = self.decide(the_gate, proofs={"proofs": [], "app": "boom"})
        self.assertEqual((decision["state"], decision["app"]), ("blocked", "boom"))
        self.assertIn("fresh thread", decide.comment(decision, "now", the_gate, RUN))

    def test_a_step_that_left_nothing_behind_or_crashed_never_passes(self):
        crashed = {"status": "crashed"}
        for found in [{"old_tests": None}, {"review_code": None}, {"review_code": crashed}, {"proofs": None},
                      {"proofs": {"proofs": [proof()]}}, {"proofs": {"proofs": [proof()]}, "confirmed": crashed}]:
            with self.subTest(found):
                self.assertEqual(self.decide(**found)["state"], "broken")
        self.assertEqual(self.decide(gate(reviewers=["code", "security"]))["state"], "broken")
        self.assertEqual(decide.decide(None, {}, RUN)["state"], "broken")

    def test_a_used_up_plan_waits(self):
        limit = {"status": "limit", "resets": 200}
        self.assertEqual(self.decide(review_code=limit)["state"], "waiting")
        self.assertEqual(self.decide(proofs={"proofs": [proof()]}, confirmed=limit)["state"], "waiting")

    def test_a_used_up_plan_is_waited_out_until_it_resets(self):
        self.assertEqual(self.decide(review_code={"status": "limit", "resets": 200})["resets"], 200)
        self.assertEqual(self.decide(proofs={"proofs": [proof()]}, confirmed={"status": "limit", "resets": 200})["resets"], 200)

    def test_the_job_that_sleeps_is_told_how_long(self):
        told = {}
        jobs = {name: {"result": "success"} for name in ("old-tests", "review")}
        left = {"gate": gate(), "old-tests": {"reasons": []}, "review-code": {"status": "limit", "resets": 1}}
        with mock.patch.multiple(decide, read_result=lambda name, commit: left.get(name), is_current=lambda *_: True, publish=mock.DEFAULT), \
                mock.patch.object(decide.github, "output", told.__setitem__), contextlib.redirect_stdout(io.StringIO()), \
                mock.patch.dict("os.environ", REPOSITORY="me/app", PULL="4", COMMIT="now", RUN=RUN, JOBS=json.dumps(jobs)):
            decide.main()
        self.assertEqual((told["state"], told["pause"]), ("waiting", 60))

    def test_how_long_to_sleep(self):
        self.assertEqual(decide.pause("waiting", 1000 + 7200, now=1000), 7200 + 60)
        self.assertEqual(decide.pause("waiting", None, now=1000), 3000, "it doesn't say when")
        self.assertEqual(decide.pause("waiting", 900, now=1000), 60, "it has just been reset")
        self.assertEqual(decide.pause("waiting", 1000 + 7 * 86400, now=1000), decide.LONGEST_SLEEP, "a weekly limit")
        self.assertEqual([decide.pause("broken", None, 1000, crashes) for crashes in range(4)], [300, 900, 2700, 8100], "an outage lasts hours")
        self.assertEqual(decide.pause("broken", None, 1000, decide.TRIES - 1), 0, "the last crash isn't tried again")
        self.assertEqual(decide.pause("pass", None, now=1000), 0)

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

    def test_a_question_about_open_findings_is_a_round_too(self):
        history = [{"state": "ask", "commit": "a", "open": [1]}, {"state": "ask", "commit": "b", "open": []}]
        self.assertEqual(decide.round_number(history, "now"), 2)

    def test_waiting_crashes_and_repeats_are_not_rounds(self):
        self.assertEqual(self.count(("blocked", "a"), ("blocked", "a"), ("waiting", "b"), ("broken", "c"), ("blocked", "now")), 2)


class ReadResult(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(folder.name)
        for name in ("gate", "proofs", "review-code"):
            github.left(name).parent.mkdir(parents=True)

    def test_only_a_result_for_this_commit_counts(self):
        github.left("gate").write_text('{"commit": "abc"}')
        self.assertEqual(decide.read_result("gate", "abc"), {"commit": "abc"})
        self.assertIsNone(decide.read_result("gate", "def"))

    def test_missing_or_broken_files_are_nothing(self):
        for text in [None, "", "[]", "{}", "null"]:
            if text is not None:
                github.left("gate").write_text(text)
            self.assertIsNone(decide.read_result("gate", "abc"), text)


    def test_only_a_job_that_succeeded_left_a_result(self):
        for name in ("proofs", "review-code"):
            github.left(name).write_text('{"commit": "abc"}')
        found = decide.read_results("abc", {"review": {"result": "success"}, "proof": {"result": "failure"}, "confirm": {"result": "skipped"}})
        self.assertIsNone(found["proofs"])
        self.assertEqual(found["review-code"], {"commit": "abc"})
        self.assertIsNone(found["old-tests"])

    def test_a_job_cannot_leave_a_result_in_the_name_of_another(self):
        # The tests of a change can put any file beside their own result.
        for path in ("gate.json", "found/gate.json", "found/proofs/gate.json"):
            Path(path).write_text('{"commit": "abc"}')
        self.assertIsNone(decide.read_result("gate", "abc"))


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

    def test_a_comment_without_a_record_is_ignored(self):
        self.assertEqual(decide.read_records([self.comment("<!-- pipeline %%% -->"), self.comment(None)]), [])


class Comment(unittest.TestCase):
    def write(self, state, the_gate=None, **more):
        decision = {"state": state, "reasons": [], "findings": [], "remarks": [], "app": None, "later": [], **more}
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
        for state, left in [("broken", 1), ("waiting", 1), ("pass", 0), ("ask", 0)]:
            self.assertEqual(len(self.write(state, the_gate)[1]["open"]), left, state)

    def test_a_first_step_that_left_nothing_behind_does_not_forget_what_is_open(self):
        text = decide.comment(decide.decide(None, {}, RUN), "abc", None, RUN)
        record = decide.read_records([{"user": {"login": "github-actions[bot]"}, "body": text}])[0]
        history = [{"state": "blocked", "commit": "a", "base": "main", "patch": "q", "approved": [], "open": [finding()]}, record]
        self.assertEqual(len(start.carry_over(history, "p", "main")["open"]), 1)

    def test_a_question_about_open_findings_shows_and_keeps_them(self):
        text, record = self.write("ask", reasons=["Still open."], findings=[finding()])
        self.assertIn("fn finds_it", text)
        self.assertEqual(len(record["open"]), 1)

    def test_an_app_that_does_not_start_shows_its_log(self):
        self.assertIn("panicked", self.write("blocked", app="panicked at x")[0])

    def test_a_judgment_that_keeps_crashing_says_that_it_gave_up(self):
        crashed = [{"state": "broken", "commit": "abcdef1234"}]
        self.assertIn("tried again automatically", self.write("broken", gate(history=crashed))[0])
        text = self.write("broken", gate(history=crashed * (decide.TRIES - 1)))[0]
        self.assertNotIn("tried again automatically", text)
        self.assertIn("coordinator", text)
        text = decide.comment(decide.decide(None, {}, RUN), "abcdef1234", None, RUN, crashed * (decide.TRIES - 1))
        self.assertIn("coordinator", text)

    def test_repeated_blocks_ask_for_a_fresh_agent_and_then_for_gus(self):
        def after(count):
            return self.write("blocked", gate(history=[{"state": "blocked", "commit": str(n)} for n in range(count)]), reasons=["x"])[0]
        self.assertNotIn("fresh thread", after(1))
        self.assertIn("fresh thread", after(2))

    def test_a_question_says_what_yes_and_no_do(self):
        text = self.write("ask", reasons=["It changes CLAUDE.md."])[0]
        for part in ["Yes:", "merges", "nothing is deployed", "No, or a question:", "project chat"]:
            self.assertIn(part, text)
        self.assertNotIn("with the problem", text)
        self.assertIn("with the problem", self.write("ask", reasons=["Still there."], findings=[finding()])[0])

    def test_the_agent_leaves_a_waiting_change_alone(self):
        self.assertIn("don't push", self.write("ask", reasons=["B."])[0])

    def test_a_question_remembers_what_was_asked(self):
        text, record = self.write("ask", gate(approved=["old"]), reasons=["B."])
        self.assertIn("Review deployments", text)
        self.assertEqual(record["approved"], ["old", decide.mark("B.")])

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
        text, _ = self.write("ask", reasons=[f"reason {n}" for n in range(1000)])
        self.assertIn("And 990 more", text)
        self.assertLess(len(text), 65536)

    def test_every_finding_is_named_and_kept_even_when_its_test_does_not_fit(self):
        many = []
        for number in range(20):
            many.append(finding(f"Problem {number}."))
            many[-1]["test"] = {"kind": "rust", "name": f"finds_{number}", "code": "".join(f"let a{n} = {number};\n" for n in range(300))}
        text, record = self.write("blocked", findings=many)
        self.assertLess(len(text), 65536)
        for number in range(20):
            self.assertIn(f"Problem {number}.", text)
        self.assertEqual(len(record["open"]), 20)

    def test_a_first_step_that_left_nothing_behind_still_gets_a_comment(self):
        text = decide.comment(decide.decide(None, {}, RUN), "abc", None, RUN)
        self.assertIn(RUN, text)


class Publish(unittest.TestCase):
    def test_waiting_for_the_limit_is_said_once_for_each_version(self):
        # Each comment wakes the agent that watches the pull request, and this is tried again every hour.
        waits = {"state": "waiting", "commit": "abc"}
        self.assertFalse(decide.is_news("waiting", "abc", [waits]))
        for state, commit, history in [("waiting", "abc", []), ("waiting", "new", [waits]), ("pass", "abc", [waits]),
                                       ("waiting", "abc", [waits, {"state": "broken", "commit": "abc"}]),
                                       ("broken", "abc", [{"state": "broken", "commit": "abc"}])]:
            self.assertTrue(decide.is_news(state, commit, history), (state, commit, history))

    def test_without_text_only_the_mark_is_set(self):
        with mock.patch.object(decide.github, "call") as call, mock.patch.object(decide.github, "comment", self.fail):
            decide.publish("me/app", 4, "abc", "main", "waiting", None, RUN)
        call.assert_called_once()

    def test_a_decision_without_its_mark_leaves_no_record(self):
        # Or a passed change would wait forever for a mark that nobody sets any more.
        calls = []

        def call(method, path, data=None, repeat=False):
            calls.append(path)
            if "/statuses/" in path:
                raise OSError("GitHub is down")
        with mock.patch.object(decide.github, "call", call), mock.patch.object(decide.github, "comment", self.fail), self.assertRaises(OSError):
            decide.publish("me/app", 4, "abc", "main", "pass", "text", RUN)
        self.assertEqual(calls, ["repos/me/app/statuses/abc"])


class Current(unittest.TestCase):
    def is_current(self, commit="now", base="main", **pull):
        pull = {"state": "open", "head": {"sha": "now"}, "base": {"ref": "main"}, **pull}
        with mock.patch.object(decide.github, "get", {"repos/me/app/pulls/7": pull}.get):
            return decide.is_current("me/app", 7, commit, base)

    def test_a_result_counts_only_for_the_version_and_target_it_judged(self):
        self.assertTrue(self.is_current())
        self.assertFalse(self.is_current(head={"sha": "newer"}))
        self.assertFalse(self.is_current(base="release"))
        self.assertFalse(self.is_current(state="closed"))

    def test_without_a_known_target_only_the_version_counts(self):
        self.assertTrue(self.is_current(base=None))
        self.assertFalse(self.is_current(commit="older", base=None))


class CarryOver(unittest.TestCase):
    PASS = {"state": "pass", "patch": "p", "base": "main", "approved": ["A."], "open": []}

    def test_the_same_change_keeps_its_review_and_answer(self):
        self.assertEqual(start.carry_over([self.PASS], "p", "main"), {"reviewed": True, "approved": ["A."], "open": []})

    def test_an_app_that_never_starts_does_not_pass_when_reviewed_again(self):
        history = [{"state": "blocked", "commit": str(number)} for number in range(4)]
        the_gate = {**gate(), "history": history, "commit": "now"}
        found = {"old-tests": {"reasons": []}, "review-code": {"status": "done"}, "review-security": None, "review-validator": None,
                 "proofs": {"proofs": [], "app": "boom"}, "confirmed": None}
        first = decide.decide(the_gate, found, "run")
        self.assertNotEqual(first["state"], "pass")
        record = decide.make_record(first, "now", the_gate)
        self.assertFalse(start.carry_over([*history, record], the_gate["patch"], the_gate["base"])["reviewed"])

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

    def test_a_version_seen_before_is_reviewed_again_while_something_is_open(self):
        history = [{**self.PASS, "state": "ask"}, {**self.PASS, "state": "blocked", "patch": "q", "open": [finding()]}]
        self.assertFalse(start.carry_over(history, "p", "main")["reviewed"])

    def test_records_from_before_there_were_reviewers_count_for_nothing(self):
        old = {"state": "pass", "commit": "a", "base": "main", "patch": "p"}
        self.assertEqual(start.carry_over([old], "p", "main"), {"reviewed": False, "approved": [], "open": []})


class Find(unittest.TestCase):
    """Which pull request to judge. Only GitHub's own records decide."""

    def setUp(self):
        self.pull = {"number": 4, "body": "Part of #7", "head": {"sha": "abc", "ref": "work"}, "base": {"ref": "main", "sha": "000"}}
        self.run = {"path": CI, "event": "pull_request", "status": "completed", "conclusion": "success",
                    "head_repository": {"full_name": "me/app"}, "run_number": 8, "run_started_at": "2026-01-01T00:00:00Z"}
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

    def test_an_issue_that_only_a_commit_closes_is_read_too(self):
        asked = []
        with mock.patch.object(start.rules, "git", return_value="Tidy up\n\nCloses #8\n"):
            start.read_issues(lambda path: asked.append(path), "me/app", "Part of #7", "base", "head")
        self.assertEqual(asked, ["repos/me/app/issues/7", "repos/me/app/issues/8"])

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

    def test_of_two_runs_from_the_same_second_the_higher_number_counts(self):
        # A push and an edited description do this. GitHub's times have whole seconds, and its list has no fixed order.
        stopped = {**self.run, "conclusion": "cancelled"}
        for order in (1, -1):
            with self.subTest(order):
                self.runs = [{**stopped, "run_number": 7}, self.run][::order]
                self.assertEqual(self.find(), self.pull)
                self.runs = [self.run, {**stopped, "run_number": 9}][::order]
                self.assert_stops("tests haven't passed")

    def test_an_old_run_that_was_started_again_is_the_newest(self):
        # It keeps its number and gets a new time.
        self.runs = [self.run, {**self.run, "conclusion": "failure", "run_number": 7, "run_started_at": "2026-01-02T00:00:00Z"}]
        self.assert_stops("tests haven't passed")

    def test_a_run_that_waits_for_someone_to_allow_it_does_not_count(self):
        self.runs = [self.run, {**self.run, "conclusion": "action_required", "run_started_at": "2026-01-02T00:00:00Z"}]
        self.assertEqual(self.find(), self.pull)
        self.runs = self.runs[1:]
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
        with mock.patch.object(start.rules, "git", return_value=""):
            issues = start.read_issues(found.get, "me/app", " ".join(f"Part of #{number}" for number in range(1, 6)), "base", "head")
        self.assertEqual(issues, {1: "text", 2: None, 3: None, 4: None, 5: ""})


if __name__ == "__main__":
    unittest.main()
