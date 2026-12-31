import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).parents[3]


def read(path):
    return (ROOT / path).read_text()


class SameVersion(unittest.TestCase):
    def test_the_image_builds_with_the_rust_that_the_tests_use(self):
        tested = re.findall(r'channel = "(.+)"', read("rust-toolchain.toml"))[0]
        self.assertIn(f"FROM rust:{tested}-", read("backend/Dockerfile"))

    def test_the_image_builds_with_the_node_that_the_tests_use(self):
        self.assertIn(f"FROM node:{read('.node-version').strip()}-", read("dashboard/Dockerfile"))

    def test_the_tests_and_the_reviewer_share_one_browser(self):
        browser = json.loads(read(".github/pipeline/config.json"))["browser"]
        self.assertIn(f"FROM {browser} AS browser", read("test-servers/Dockerfile"))

    def test_the_tests_use_the_postgres_that_the_app_runs(self):
        image = r"postgres:\d\S*@sha256:\w+"
        (tested,) = re.findall(image, read("backend/tests/common/mod.rs"))
        self.assertEqual(set(re.findall(image, read("compose.yaml"))), {tested})


if __name__ == "__main__":
    unittest.main()
