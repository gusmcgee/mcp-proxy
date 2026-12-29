import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import conflicts


def pull(mergeable, sha="abc"):
    return {"number": 4, "state": "open", "mergeable": mergeable, "head": {"sha": sha}, "base": {"ref": "development"}}


class Conflicts(unittest.TestCase):
    def test_each_version_hears_about_its_conflict_once(self):
        text = conflicts.message(pull(False), [])
        self.assertIn("merge `development`", text)
        said = [{"user": {"login": conflicts.BOT}, "body": text}]
        self.assertIsNone(conflicts.message(pull(False), said))
        self.assertIsNotNone(conflicts.message(pull(False, sha="def"), said))
        self.assertIsNotNone(conflicts.message(pull(False), [{**said[0], "user": {"login": "someone"}}]))

    def test_only_a_known_conflict_is_one(self):
        for mergeable in (True, None):
            self.assertIsNone(conflicts.message(pull(mergeable), []))

    def test_it_waits_until_github_knows(self):
        answers = [pull(None), pull(None), pull(False)]
        with mock.patch.object(conflicts.github, "get", lambda _: answers.pop(0)), mock.patch.object(conflicts.time, "sleep"):
            self.assertIs(conflicts.read_pull("me/app", 4)["mergeable"], False)

    def test_it_tells_the_one_with_a_conflict(self):
        pulls = {4: pull(True), 5: {**pull(False), "number": 5}}
        with mock.patch.object(conflicts.github, "get", lambda path: pulls[int(path.split("/")[-1])]), \
                mock.patch.object(conflicts.github, "pages", lambda path: list(pulls.values()) if "/pulls" in path else []), \
                mock.patch.object(conflicts.github, "comment") as comment, mock.patch.dict("os.environ", REPOSITORY="me/app"), \
                mock.patch.object(conflicts, "set_status") as status:
            conflicts.main()
            self.assertEqual([call.args[1] for call in comment.call_args_list], [5])
            status.assert_not_called()

    def test_a_changed_pull_request_loses_its_pass_at_once(self):
        with mock.patch.object(conflicts.github, "get", lambda _: pull(False)), mock.patch.object(conflicts.github, "pages", lambda _: []), \
                mock.patch.object(conflicts.github, "comment") as comment, mock.patch.object(conflicts, "set_status") as status, \
                mock.patch.dict("os.environ", REPOSITORY="me/app", PULL="4", RUN="run"):
            conflicts.main()
        status.assert_called_once_with("me/app", "abc", "development", "running", "run")
        comment.assert_called_once()


if __name__ == "__main__":
    unittest.main()
