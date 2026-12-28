import contextlib
import io
import sys
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import decide
import release

ASKED = {"state": "ask", "commit": "now", "base": "main", "patch": "p", "approved": ["mark"], "open": [{"title": "Still there"}]}


class Release(unittest.TestCase):
    """This is what lets a change merge after Gus pressed the button."""

    def release(self, *records, head="now", author=decide.BOT):
        pull = {"state": "open", "head": {"sha": head}, "base": {"ref": "main"}}
        comments = [{"user": {"login": author}, "body": decide.write_record(record)} for record in records]
        with mock.patch.multiple(release.github, get=lambda path: pull, pages=lambda path: comments, call=mock.DEFAULT, comment=mock.DEFAULT) as github, \
                mock.patch.dict("os.environ", REPOSITORY="me/app", PULL="7", COMMIT="now", BASE="main", RUN="run"), \
                contextlib.redirect_stdout(io.StringIO()):
            try:
                release.main()
            finally:
                self.call, self.comment = github["call"], github["comment"]

    def assert_nothing_happened(self):
        self.call.assert_not_called()
        self.comment.assert_not_called()

    def test_the_button_passes_the_version_gus_was_asked_about(self):
        self.release({**ASKED, "commit": "older"}, ASKED)
        path, data = self.call.call_args.args[1:]
        self.assertEqual((path, data["context"], data["state"]), ("repos/me/app/statuses/now", "ready for main", "success"))
        record, = decide.read_records([{"user": {"login": decide.BOT}, "body": self.comment.call_args.args[2]}])
        # What Gus said yes to is remembered, and the problems it was approved with don't come back.
        self.assertEqual(record, {**ASKED, "state": "pass", "open": []})

    def test_the_button_does_nothing_for_a_version_that_came_after_the_question(self):
        self.release(ASKED, head="newer")
        self.assert_nothing_happened()

    def test_the_button_never_passes_what_was_not_asked(self):
        for records in ([ASKED, {**ASKED, "state": "blocked"}], [{**ASKED, "commit": "older"}]):
            with self.assertRaises(SystemExit):
                self.release(*records)
            self.assert_nothing_happened()


if __name__ == "__main__":
    unittest.main()
