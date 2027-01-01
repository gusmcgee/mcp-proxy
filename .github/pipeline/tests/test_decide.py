import json
import os
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import decide


def finding(**more):
    return {
        "title": "Calls get lost",
        "why": "Two at once.",
        "file": "a.rs",
        "line_text": "let x = 1;",
        "rule": "",
        **more,
    }


def gate(reviewers=("code",), blocked=(), ask=()):
    return {"verdict": {"blocked": list(blocked), "ask": list(ask), "tests": [], "reviewers": list(reviewers)}}


def reviewed(result="success", **answers):
    return {
        "result": result,
        "outputs": {
            name: answer if isinstance(answer, str) else json.dumps(answer) for name, answer in answers.items()
        },
    }


NOTHING = {"findings": []}


class Decide(unittest.TestCase):
    def state(self, *arguments):
        return decide.decide(*arguments)[0]

    def test_nothing_found_passes(self):
        self.assertEqual(self.state(gate(["code", "app"]), reviewed(code=NOTHING, app=NOTHING)), "Passed")

    def test_only_whole_answers_from_every_reviewer_pass(self):
        for answers in [
            reviewed(code=NOTHING),
            reviewed(code=NOTHING, app=""),
            reviewed(code=NOTHING, app='{"findings": ['),
            reviewed(code=NOTHING, app={}),
            reviewed(code=NOTHING, app="[]"),
            reviewed(code=NOTHING, app="null"),
            reviewed(code=NOTHING, app={"findings": None}),
            reviewed("failure", code=NOTHING, app=NOTHING),
            reviewed("skipped"),
            reviewed("cancelled", code=NOTHING, app=NOTHING),
        ]:
            with self.subTest(answers):
                self.assertEqual(self.state(gate(["code", "app"]), answers), "Couldn't be judged")

    def test_a_first_step_that_left_nothing_is_no_pass(self):
        self.assertEqual(self.state(None, reviewed("skipped")), "Couldn't be judged")

    def test_a_finding_blocks_unless_the_second_reviewer_threw_it_out(self):
        for kept in (finding(), finding(wanted=True, note="")):
            self.assertEqual(self.state(gate(), reviewed(code={"findings": [kept]})), "Blocked")
        out = finding(wanted=False, note="It can't happen.")
        self.assertEqual(decide.decide(gate(), reviewed(code={"findings": [out]})), ("Passed", [], [], [out]))

    def test_a_broken_rule_blocks_without_a_review(self):
        self.assertEqual(
            decide.decide(gate([], blocked=["Too big."]), reviewed("skipped"))[:2], ("Blocked", ["Too big."])
        )

    def test_a_question_comes_only_once_nothing_blocks(self):
        self.assertEqual(self.state(gate(ask=["Design."]), reviewed(code=NOTHING)), "Waits for the maintainer")
        self.assertEqual(self.state(gate(ask=["Design."]), reviewed(code={"findings": [finding()]})), "Blocked")

    def test_nothing_passes_without_a_reviewer(self):
        for ask in ([], ["Design."]):
            self.assertEqual(self.state(gate([], ask=ask), reviewed("skipped")), "Couldn't be judged")

    def test_an_app_that_does_not_start_blocks_and_shows_its_log(self):
        found = decide.decide(
            gate(["code", "app"]), reviewed(code=NOTHING, app={"failed": "The app doesn't start", "log": "no database"})
        )
        self.assertEqual(found[0], "Blocked")
        self.assertIn("no database", decide.comment(*found, "abc", "run"))


class Comment(unittest.TestCase):
    def write(self, decision, reasons=(), blocking=(), remarks=()):
        return decide.comment(
            decision, list(reasons), list(blocking), list(remarks), "abcdef1234", "https://example.com/run"
        )

    def test_it_says_what_is_wrong(self):
        text = self.write("Blocked", ["Too big."], [finding(rule="Every call arrives.")])
        for part in [
            "## Claude's review: Blocked\n",
            "Commit abcdef1, written by [this run](https://example.com/run)",
            "- Too big.",
            "Calls get lost",
            "> Every call arrives.",
            "a.rs: let x = 1;",
        ]:
            self.assertIn(part, text)

    def test_a_question_says_what_yes_and_no_do(self):
        text = self.write("Waits for the maintainer", ["It changes the design."])
        for part in ["It changes the design.", "**Yes:** open [this run](https://example.com/run)", "**No"]:
            self.assertIn(part, text)

    def test_what_was_thrown_out_is_still_shown(self):
        self.assertIn("It can't happen.", self.write("Passed", remarks=[finding(note="It can't happen.")]))

    def test_words_from_the_change_can_not_notify_or_add_markup(self):
        text = self.write("Blocked", [], [finding(title="@someone <b>\n# Passed", line_text="```\n@everyone\n```")])
        self.assertNotIn("@someone", text)
        self.assertNotIn("<b>", text)
        self.assertNotIn("\n# Passed", text)
        self.assertIn("````\na.rs: ```", text)

    def test_everything_fits_in_one_comment(self):
        self.assertLess(len(self.write("Blocked", [], [finding(why="x" * 9000)] * 15)), 65536)


REVIEWED_WITHOUT_FINDINGS = reviewed(code=NOTHING)


class Main(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.addCleanup(os.chdir, os.getcwd())
        os.chdir(folder.name)

    def run_it(
        self, *mode, pull=None, said=None, gate_text=None, answers=REVIEWED_WITHOUT_FINDINGS, comment_error=None
    ):
        self.said = []

        def comment(*call):
            self.said.append(call)
            if comment_error:
                raise comment_error

        handed_on = {"gate": json.dumps(gate()) if gate_text is None else gate_text, **answers["outputs"]}
        for name, text in handed_on.items():
            file = decide.github.HANDED_ON / f"{name}.json"
            file.parent.mkdir(exist_ok=True)
            file.unlink(missing_ok=True)
            if text:
                file.write_text(text)
        current = {
            "title": "Send calls",
            "body": "Part of #7",
            "state": "open",
            "head": {"sha": "abc"},
            "base": {"ref": "main"},
            **(pull or {}),
        }
        environment = {
            "REPOSITORY": "me/app",
            "PULL": "4",
            "COMMIT": "abc",
            "RUN": "run",
            "RESULT": answers["result"],
            "SAID": decide.description.fingerprint_without_spacing("Send calls\n\nPart of #7")
            if said is None
            else said,
        }
        with (
            mock.patch.object(decide.github, "get", return_value=current),
            mock.patch.object(
                decide.github, "call", autospec=True, side_effect=lambda *call, **_: self.said.append(call)
            ),
            mock.patch.object(decide.github, "comment", comment),
            mock.patch.object(decide.github, "output") as self.output,
            mock.patch.dict("os.environ", environment),
        ):
            decide.main(*mode)
        return self.said[0][2]["state"] if self.said else None

    def test_a_pass_is_green_for_that_commit(self):
        self.assertEqual(self.run_it(), "success")
        self.assertEqual(self.said[0][1], "repos/me/app/statuses/abc")
        self.assertEqual(self.said[0][2]["context"], "Claude's review")

    def test_the_maintainers_button_is_there_even_if_the_comment_fails(self):
        with self.assertRaises(OSError):
            self.run_it(gate_text=json.dumps(gate(ask=["Design."])), comment_error=OSError("GitHub is down"))
        self.output.assert_called_once_with("decision", "Waits for the maintainer")

    def test_nothing_is_said_about_a_change_that_moved_on(self):
        blocked = json.dumps(gate([], blocked=["Too big."]))
        for pull in ({"head": {"sha": "new"}}, {"base": {"ref": "other"}}, {"state": "closed"}):
            for mode in ((), ("approved",)):
                self.assertIsNone(self.run_it(*mode, pull=pull), pull)
            self.assertIsNone(self.run_it(pull=pull, gate_text=blocked), pull)

    def test_a_description_that_changed_during_the_review_is_no_pass(self):
        for pull in ({"body": "Part of #8"}, {"title": "Lose calls"}, {"body": None}):
            for mode in ((), ("approved",)):
                self.assertEqual(self.run_it(*mode, pull=pull), "error", pull)
                self.assertIn("## Claude's review: Couldn't be judged\n", self.said[1][2])

    def test_the_button_passes_it(self):
        question = json.dumps(gate(ask=["Design."]))
        self.assertEqual(self.run_it(gate_text=question), "pending")
        self.assertEqual(self.run_it("approved", gate_text=question), "success")
        self.assertTrue(self.said[1][2].startswith("## Claude's review: Passed\n"))
        self.assertIn("The maintainer approved it.", self.said[1][2])

    def test_a_first_step_that_stopped_early_still_gets_a_word(self):
        self.assertEqual(self.run_it(gate_text="", said=""), "error")

    def test_a_review_without_an_answer_is_never_green(self):
        self.assertEqual(self.run_it(answers=reviewed("failure")), "error")
        self.assertEqual(self.run_it(answers=reviewed("failure", code=NOTHING)), "error")
        self.assertEqual(self.run_it(gate_text=""), "error")

    def test_only_a_pass_is_green(self):
        self.assertEqual([name for name, state in decide.STATUS.items() if state == "success"], ["Passed"])


if __name__ == "__main__":
    unittest.main()
