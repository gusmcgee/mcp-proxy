import io
import sys
import tempfile
import unittest
from email.message import Message
from pathlib import Path
from unittest import mock
from urllib.error import HTTPError

sys.path.insert(0, str(Path(__file__).parents[1]))
import github


class Call(unittest.TestCase):
    def call(self, method, status_codes, **more):
        def answer(request, timeout):
            code = status_codes[urlopen.call_count - 1]
            if code != 200:
                raise HTTPError("x", code, "no", Message(), None)
            return io.BytesIO(b"{}")

        with (
            mock.patch.object(github.urllib.request, "urlopen", side_effect=answer) as urlopen,
            mock.patch.object(github.time, "sleep"),
            mock.patch.dict("os.environ", GH_TOKEN="t"),
        ):
            try:
                github.call(method, "x", **more)
            except HTTPError:
                return urlopen.call_count, "failed"
            return urlopen.call_count, "done"

    def test_a_hiccup_is_tried_again_when_that_is_safe(self):
        self.assertEqual(self.call("GET", [500, 502, 200]), (3, "done"))
        self.assertEqual(self.call("POST", [500, 200], safe_to_repeat=True), (2, "done"))

    def test_a_comment_is_never_posted_twice(self):
        self.assertEqual(self.call("POST", [500, 200]), (1, "failed"))

    def test_a_refusal_is_final(self):
        self.assertEqual(self.call("GET", [404, 200]), (1, "failed"))


class HandOn(unittest.TestCase):
    def test_what_one_job_hands_on_another_reads(self):
        value = {"why": "It sends a login.\nTwice. \U0001f600"}
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        with mock.patch.object(github, "HANDED_ON", Path(folder.name, "handed-on")):
            github.hand_on("whole", value)
            github.hand_on("sort", [])
            self.assertEqual((github.handed_on("whole"), github.handed_on("sort")), (value, []))


if __name__ == "__main__":
    unittest.main()
