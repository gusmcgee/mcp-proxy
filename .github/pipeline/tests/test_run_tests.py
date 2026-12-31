import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).parents[1] / "run_tests.py"
sys.path.insert(0, str(Path(__file__).parents[1]))
import run_tests

FAILURE = "error: 1 target failed:\n    `--test x`\n"


def cargo_prints(path, *lines, announced=None):
    count = len(lines) if announced is None else announced
    body = "\n".join(f"test {line}" for line in lines)
    return (
        f"     Running {path} (target/debug/deps/x-0123)\n\n"
        f"running {count} tests\n{body}\n\n"
        f"test result: ok. {count} passed; 0 failed\n\n"
    )


class Parse(unittest.TestCase):
    def test_names_each_test_by_its_file(self):
        output = cargo_prints("tests/examples.rs", "one_word ... ok", "empty_box ... FAILED") + FAILURE
        self.assertEqual(
            run_tests.parse(output, 101),
            {"examples::one_word": "ok", "examples::empty_box": "FAILED"},
        )

    def test_names_a_test_by_its_file_when_one_program_holds_several(self):
        output = cargo_prints("tests/all.rs", "examples::one_word ... ok", "store::one_word ... ok", "alone ... ok")
        self.assertEqual(
            run_tests.parse(output, 0), {"examples::one_word": "ok", "store::one_word": "ok", "all::alone": "ok"}
        )

    def test_same_test_name_in_two_files_stays_apart(self):
        output = cargo_prints("tests/a.rs", "works ... ok") + cargo_prints("tests/b.rs", "works ... FAILED") + FAILURE
        self.assertEqual(run_tests.parse(output, 101), {"a::works": "ok", "b::works": "FAILED"})

    def test_reads_unit_tests_and_ignored_tests(self):
        output = cargo_prints("unittests src/lib.rs", "inner::adds ... ok", "slow ... ignored, takes long")
        self.assertEqual(
            run_tests.parse(output, 0),
            {"src/lib.rs::inner::adds": "ok", "src/lib.rs::slow": "ignored"},
        )

    def test_a_should_panic_test_keeps_its_plain_name(self):
        output = cargo_prints("tests/a.rs", "boom - should panic ... ok")
        self.assertEqual(run_tests.parse(output, 0), {"a::boom": "ok"})

    def test_a_program_that_died_halfway_is_unreadable(self):
        output = cargo_prints("tests/a.rs", "first ... ok", announced=3)
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(output, 0)

    def test_a_program_that_never_reported_a_result_is_unreadable(self):
        output = "     Running tests/a.rs (target/x)\n\nrunning 1 test\ntest first ... ok\n"
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(output, 0)

    def test_a_program_that_died_before_counting_its_tests_is_unreadable(self):
        output = "     Running tests/a.rs (target/x)\n" + cargo_prints("tests/b.rs", "fine ... ok")
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(output, 0)

    def test_a_compile_error_is_unreadable(self):
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse('error: could not compile `placeholder` (test "a")\n', 101)

    def test_a_later_compile_error_is_unreadable_too(self):
        output = cargo_prints("tests/a.rs", "fine ... ok") + "error: could not compile `placeholder`\n"
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(output, 0)

    def test_a_failing_exit_with_no_explanation_is_unreadable(self):
        with self.assertRaises(run_tests.Unreadable):
            run_tests.parse(cargo_prints("tests/a.rs", "fine ... ok"), 101)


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


class RealCargo(unittest.TestCase):
    LISTED = "#[test] fn later() { panic!() }"

    def run_project(self, files, listed="examples::later"):
        with tempfile.TemporaryDirectory() as folder:
            files = {
                "Cargo.toml": '[package]\nname = "demo"\nversion = "0.0.0"\nedition = "2024"\n',
                "src/lib.rs": "",
                "tests/examples.rs": f"{self.LISTED}\n#[test] fn now() {{}}",
                "list.txt": listed,
                **files,
            }
            for path, text in files.items():
                file = Path(folder, path)
                file.parent.mkdir(parents=True, exist_ok=True)
                file.write_text(text)
            subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=folder, check=True, capture_output=True)
            return subprocess.run(
                [sys.executable, SCRIPT, folder, f"{folder}/list.txt"],
                capture_output=True,
                text=True,
                check=False,
            )

    def assert_green(self, done, text):
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        self.assertIn(text, done.stdout)

    def assert_red(self, done, text):
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn(text, done.stderr)

    def test_a_listed_failure_is_green(self):
        self.assert_green(self.run_project({}), "1 tests passed, 1 not built yet")

    def test_a_failure_hidden_behind_a_test_with_the_same_name_is_red(self):
        done = self.run_project(
            {
                "tests/a/main.rs": "#[test] fn works() { panic!() }",
                "tests/b/main.rs": "#[test] fn works() {}",
            }
        )
        self.assert_red(done, "main::works")

    def test_a_program_that_crashes_after_its_tests_passed_is_red(self):
        crash = """
            extern "C" fn die() { std::process::abort() }
            unsafe extern "C" { fn atexit(f: extern "C" fn()) -> i32; }
            #[test] fn fine() { unsafe { atexit(die); } }
        """
        self.assert_red(self.run_project({"tests/z.rs": crash}), "can't trust this run")

    def test_a_test_file_cargo_does_not_pick_up_is_red(self):
        done = self.run_project({"tests/api/total.rs": "#[test]\nfn adds() { panic!() }"})
        self.assert_red(done, "adds is written in tests/api/total.rs but never ran")

    def test_a_test_compiled_out_is_red(self):
        done = self.run_project({"tests/z.rs": "#![cfg(windows)]\n#[test]\n#[should_panic]\npub fn gone() {}"})
        self.assert_red(done, "gone is written in tests/z.rs but never ran")

    def test_a_second_crate_is_tested_too(self):
        done = self.run_project(
            {
                "Cargo.toml": '[workspace]\nmembers = ["more"]\n[package]\nname = "demo"\nversion = "0.0.0"\nedition = "2024"\n',
                "more/Cargo.toml": '[package]\nname = "more"\nversion = "0.0.0"\nedition = "2024"\n',
                "more/src/lib.rs": "",
                "more/tests/more.rs": "#[test] fn broken() { panic!() }",
            }
        )
        self.assert_red(done, "more::broken failed")

    def test_mixed_doc_tests_are_readable(self):
        docs = (
            "/// ```\n/// assert!(true);\n/// ```\n/// ```compile_fail\n/// let x: u8 = true;\n/// ```\npub fn f() {}"
        )
        self.assert_green(self.run_project({"src/lib.rs": docs}), "3 tests passed")


class ReadList(unittest.TestCase):
    def test_skips_comments_and_blank_lines(self):
        text = "# why\n\nexamples::empty_box\n  examples::other  # later\n"
        self.assertEqual(run_tests.read_list(text), ["examples::empty_box", "examples::other"])


if __name__ == "__main__":
    unittest.main()
