import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1]))
import run_tests


def program(path, *lines, announced=None):
    """What cargo prints for one test program."""
    count = len(lines) if announced is None else announced
    body = "\n".join(f"test {line}" for line in lines)
    return (
        f"     Running {path} (target/debug/deps/x-0123)\n\n"
        f"running {count} tests\n{body}\n\n"
        f"test result: ok. {count} passed; 0 failed\n\n"
    )


class Parse(unittest.TestCase):
    def test_names_each_test_by_its_file(self):
        output = program("tests/examples.rs", "one_word ... ok", "empty_box ... FAILED")
        self.assertEqual(
            run_tests.parse(output),
            {"examples::one_word": "ok", "examples::empty_box": "FAILED"},
        )

    def test_same_test_name_in_two_files_stays_apart(self):
        output = program("tests/a.rs", "works ... ok") + program("tests/b.rs", "works ... FAILED")
        self.assertEqual(run_tests.parse(output), {"a::works": "ok", "b::works": "FAILED"})

    def test_reads_unit_tests_and_ignored_tests(self):
        output = program("unittests src/lib.rs", "inner::adds ... ok", "slow ... ignored, takes long")
        self.assertEqual(
            run_tests.parse(output),
            {"src/lib.rs::inner::adds": "ok", "src/lib.rs::slow": "ignored"},
        )

    def test_a_should_panic_test_keeps_its_plain_name(self):
        output = program("tests/a.rs", "boom - should panic ... ok")
        self.assertEqual(run_tests.parse(output), {"a::boom": "ok"})

    def test_a_program_that_died_halfway_is_unreadable(self):
        output = program("tests/a.rs", "first ... ok", announced=3)
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(output)

    def test_a_program_that_never_reported_a_result_is_unreadable(self):
        output = "     Running tests/a.rs (target/x)\n\nrunning 1 test\ntest first ... ok\n"
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(output)

    def test_a_program_that_died_before_counting_its_tests_is_unreadable(self):
        output = "     Running tests/a.rs (target/x)\n" + program("tests/b.rs", "fine ... ok")
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(output)

    def test_a_compile_error_is_unreadable(self):
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse("error: could not compile `placeholder` (test \"a\")\n")

    def test_a_later_compile_error_is_unreadable_too(self):
        output = program("tests/a.rs", "fine ... ok") + "error: could not compile `placeholder`\n"
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(output)


class Judge(unittest.TestCase):
    def test_all_passing_is_fine(self):
        self.assertEqual(run_tests.judge({"a::x": "ok"}, []), [])

    def test_a_failure_is_a_problem(self):
        self.assertEqual(run_tests.judge({"a::x": "FAILED"}, []), ["a::x failed"])

    def test_a_listed_test_may_fail(self):
        self.assertEqual(run_tests.judge({"a::x": "ok", "a::y": "FAILED"}, ["a::y"]), [])

    def test_a_listed_test_that_passes_must_leave_the_list(self):
        problems = run_tests.judge({"a::y": "ok"}, ["a::y"])
        self.assertEqual(problems, ["a::y passes now, so take it off the not-built-yet list"])

    def test_a_listed_test_must_exist(self):
        problems = run_tests.judge({"a::x": "ok"}, ["a::gone"])
        self.assertEqual(problems, ["a::gone is on the not-built-yet list but doesn't exist"])

    def test_a_switched_off_test_is_a_problem(self):
        self.assertEqual(run_tests.judge({"a::x": "ignored"}, []), ["a::x is switched off"])

    def test_a_listed_test_may_not_be_switched_off(self):
        self.assertEqual(run_tests.judge({"a::x": "ignored"}, ["a::x"]), ["a::x is switched off"])

    def test_no_tests_at_all_is_a_problem(self):
        self.assertEqual(run_tests.judge({}, []), ["no tests ran"])


class ReadList(unittest.TestCase):
    def test_skips_comments_and_blank_lines(self):
        text = "# why\n\nexamples::empty_box\n  examples::other  # later\n"
        self.assertEqual(run_tests.read_list(text), ["examples::empty_box", "examples::other"])


if __name__ == "__main__":
    unittest.main()
