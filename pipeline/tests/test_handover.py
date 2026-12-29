import re
import unittest
from pathlib import Path

GITHUB = Path(__file__).resolve().parents[2] / ".github"
REVIEW = (GITHUB / "workflows/review.yml").read_text()
COLLECT = (GITHUB / "actions/collect/action.yml").read_text()


class Handover(unittest.TestCase):
    """How the review's jobs hand their results on. Some of them run the change's code, so what they leave can be anything."""

    def test_files_of_other_jobs_only_come_through_collect(self):
        self.assertNotIn("actions/download-artifact", REVIEW)
        self.assertIn("uses: ./.github/actions/collect", REVIEW)

    def test_each_result_is_asked_for_by_its_number_and_gets_its_own_folder(self):
        steps = COLLECT.split("    - if: ")[1:]
        self.assertEqual(COLLECT.count("actions/download-artifact"), len(steps))
        folders = []
        for step in steps:
            wanted = step.split("\n")[0]
            self.assertIn(f"artifact-ids: ${{{{ {wanted} }}}}\n", step, "without a number it would fetch everything")
            folders += re.findall(r"^        path: found/([\w-]+)$", step, re.M)
        self.assertEqual(len(folders), len(steps))
        self.assertEqual(len(set(folders)), len(steps))

    def test_every_result_that_is_saved_is_collected(self):
        jobs = dict(re.findall(r"^  ([\w-]+):\n((?:    .*\n|\n|  +#.*\n)+)", REVIEW, re.M))
        given = {f"{job}.outputs.{name}" for job, text in jobs.items()
                 for name in re.findall(r"^      (\w+): \$\{\{ .*steps\.save\.outputs\.artifact-id", text, re.M)}
        self.assertEqual(REVIEW.count("actions/upload-artifact"), REVIEW.count("id: save"))
        self.assertEqual(given, set(re.findall(r"^    - if: fromJSON\(inputs\.needs\)\.(\S+)$", COLLECT, re.M)))
        self.assertEqual(len(given), 7)

    def test_nothing_in_a_review_can_write_to_the_cache_of_main(self):
        self.assertRegex(REVIEW, r"(?m)^cache-mode: none$")
        self.assertEqual(REVIEW.count("cache-mode"), 1)


if __name__ == "__main__":
    unittest.main()
