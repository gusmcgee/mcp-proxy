import json
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import limit


class Limit(unittest.TestCase):
    """Whether it sleeps, with a stand-in for Claude Code."""

    def sleeps(self, status, exit_code):
        said = [{"type": "rate_limit_event", "rate_limit_info": {"status": status, "resetsAt": int(time.time()) + 3600}},
                {"type": "result", "is_error": exit_code != 0, "result": "", "api_error_status": 429 if exit_code else None}]
        with tempfile.TemporaryDirectory() as folder:
            fake = Path(folder, "claude")
            fake.write_text(f"#!/usr/bin/env python3\nimport sys\nassert '--verbose' in sys.argv\nprint({json.dumps(said)!r})\nsys.exit({exit_code})\n")
            fake.chmod(0o755)
            with mock.patch.object(limit.review, "CLAUDE", fake), mock.patch.object(limit, "sleep") as sleep:
                limit.main()
        return [call.args[0] for call in sleep.call_args_list]

    def test_a_used_up_plan_is_waited_out_and_its_threads_get_time_to_go_on(self):
        [seconds] = self.sleeps("rejected", 1)
        self.assertAlmostEqual(seconds, 3600 + 60 + limit.TIME_TO_GO_ON, delta=30)

    def test_it_does_not_wait_otherwise(self):
        self.assertEqual(self.sleeps("allowed", 0), [])


if __name__ == "__main__":
    unittest.main()
