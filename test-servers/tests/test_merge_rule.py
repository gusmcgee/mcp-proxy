import unittest


class MergeRule(unittest.TestCase):
    def test_only_changes_that_pass_can_merge(self):
        self.assertEqual("passed", "failed")
