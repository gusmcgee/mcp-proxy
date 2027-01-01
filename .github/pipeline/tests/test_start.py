import json
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import github
import start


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
            by(bot, f"{start.decide.heading('Blocked')} one"),
            by(bot, f"{start.decide.heading('Blocked')} two"),
            by(bot, start.decide.heading("Passed")),
            by("stranger", f"{start.decide.heading('Blocked')} three"),
        ]
        self.assertEqual(start.last_findings(said), f"{start.decide.heading('Blocked')} two")
        self.assertEqual(start.last_findings(said[2:]), "")


class NewestCommit(unittest.TestCase):
    def find(self, *answers, pushed="new"):
        with (
            mock.patch.object(start, "find", side_effect=[head and {"head": {"sha": head}} for head in answers]),
            mock.patch.object(start.time, "sleep"),
        ):
            pull = start.find_with_its_newest_commit("me/app", "work", pushed)
        return pull and pull["head"]["sha"]

    def test_it_asks_again_while_github_still_shows_the_state_before_the_push(self):
        self.assertEqual(self.find("old", None, "new"), "new")

    def test_it_goes_on_with_what_is_there_if_that_never_comes(self):
        self.assertEqual(self.find("newer", "newer", "newer", "newer"), "newer")
        self.assertIsNone(self.find(None, None, None, None))

    def test_a_review_started_by_hand_waits_for_no_commit(self):
        self.assertEqual(self.find("any", pushed=""), "any")


class Main(unittest.TestCase):
    def judge(self, blocked=(), body="Part of #7", tests_changed=(), comments=(), found=True, issues=None):
        pull, self.done = (
            found and {"number": 4, "title": "Closes #8", "body": body, "head": {"sha": "abc"}},
            [],
        )
        change = mock.Mock(new_list=["examples::later"], commit_messages="Closes #9")
        verdict = {"blocked": list(blocked), "ask": [], "tests": [*tests_changed], "reviewers": ["code"]}
        environment = {"REPOSITORY": "me/app", "BRANCH": "work", "RUN": "this run", "PUSHED": ""}

        def did(name, result=None):
            return lambda *arguments, **_: self.done.append((name, *arguments)) or result

        with (
            mock.patch.object(start, "find", return_value=pull),
            mock.patch.object(start.time, "sleep"),
            mock.patch.object(start.decide, "set_status", did("status")),
            mock.patch.object(github, "output", did("output")),
            mock.patch.object(github, "hand_on", did("file")),
            mock.patch.object(start.rules, "git", did("git")),
            mock.patch.object(start.rules, "merge_base", return_value="000"),
            mock.patch.object(start, "read_issues", return_value=issues or {}) as self.read,
            mock.patch.object(start.rules, "load", return_value=change) as self.load,
            mock.patch.object(start.rules, "judge", return_value=verdict),
            mock.patch.object(github, "pages", return_value=list(comments)),
            mock.patch.dict("os.environ", environment),
        ):
            start.main()
        return {name: value for what, name, value in (step for step in self.done if step[0] in ("output", "file"))}

    def test_an_old_pass_ends_before_anything_else(self):
        found = self.judge()
        self.assertEqual(self.done[0], ("status", "me/app", "abc", "Claude is reviewing", "this run"))
        self.assertEqual(start.decide.STATUS["Claude is reviewing"], "pending")
        self.assertEqual((found["pull"], found["commit"], found["reviewers"]), (4, "abc", ["code"]))
        self.assertEqual(found["gate"]["unbuilt"], ["examples::later"])
        json.dumps(found["gate"])

    def test_text_that_others_wrote_is_handed_on_as_a_file_because_github_drops_an_output_that_looks_like_a_login(self):
        self.judge(body="Send `Authorization: Bearer abc`")
        self.assertIn("gate", [name for what, name, *_ in self.done if what == "file"])
        self.assertNotIn("Bearer", str([step for step in self.done if step[0] == "output"]))

    def test_the_reviewers_are_named_only_once_what_they_need_is_there(self):
        self.judge()
        steps = [step[:2] for step in self.done]
        self.assertLess(steps.index(("file", "gate")), steps.index(("output", "reviewers")))

    def test_the_title_counts_too_because_github_can_make_it_the_message_of_the_merge(self):
        self.judge()
        self.assertEqual(self.read.call_args.args[2], "Closes #8\n\nPart of #7")
        self.assertEqual(self.load.call_args.args[4], "Closes #8\n\nPart of #7")

    def test_nothing_happens_without_a_pull_request(self):
        self.assertEqual((self.judge(found=None), self.done), ({}, []))

    def test_the_line_of_claudes_threads_is_neither_shown_nor_counted_as_a_change(self):
        line = "_Requested by **Some One** · [project thread](https://claude.ai/code/project/chan_1)_\n"
        with_it, without = self.judge(body=f"{line}Part of #7"), self.judge()
        self.assertEqual(with_it["gate"]["description"], "Closes #8\n\nPart of #7")
        self.assertEqual(with_it["said"], without["said"])
        self.assertNotEqual(self.judge(body="Part of #9")["said"], without["said"])

    def test_long_text_is_cut_so_that_the_change_still_fits_in_the_prompt(self):
        gate = self.judge(
            body="x" * 60000,
            tests_changed=["It deletes the test file `talk.rs`."] * 9000,
            issues={8: "x" * 60000},
        )["gate"]
        self.assertLess(len(json.dumps(gate)), 50_000)
        self.assertTrue(gate["description"].startswith("Closes #8"))

    def test_an_earlier_review_is_handed_on_and_skips_no_reviewer(self):
        blocked = start.decide.comment("Blocked", ["Calls get lost"], [], [], "abc", "run")
        found = self.judge(comments=[{"user": {"login": start.decide.BOT}, "body": blocked}])
        self.assertEqual((found["gate"]["earlier"], found["reviewers"]), (blocked, ["code"]))

    def test_the_text_of_the_issues_it_closes_is_handed_on(self):
        found = self.judge(issues={7: "for later", 8: "a page", 9: "a button"})
        self.assertEqual(found["gate"]["closes"], "#8\na page\n\n#9\na button")

    def test_a_closed_issue_that_is_not_open_has_no_text(self):
        self.assertEqual(self.judge(issues={8: None})["gate"]["closes"], "")

    def test_a_blocked_change_gets_no_reviewers(self):
        self.assertEqual(self.judge(blocked=["Too big."])["reviewers"], [])


if __name__ == "__main__":
    unittest.main()
