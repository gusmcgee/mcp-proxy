import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).parents[1]))
import prove

CONFIG = {"projects": [{"folder": "app", "tests": "app/tests"}], "design": ["DESIGN.md"]}
MANIFEST = '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2024"\n'


def finding(kind="rust", code="", name="finds_it", **more):
    return {"title": "t", "why": "w", "file": "app/src/lib.rs", "line_text": "", "rule": "",
            "reviewer": "code", "test": {"kind": kind, "name": name, "code": code}, **more}


class RustProof(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        folder = tempfile.TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        cls.repo = Path(folder.name)
        for path, text in {"Cargo.toml": MANIFEST, "src/lib.rs": "pub fn n() -> u8 { 4 }", "tests/mine.rs": "#[test] fn mine() {}"}.items():
            file = cls.repo / "app" / path
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(text)
        subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=cls.repo / "app", check=True, capture_output=True)

    def run_test(self, code, name="finds_it"):
        return prove.rust_test(self.repo, CONFIG, finding(code=code, name=name))[0]

    def test_a_failing_test_fails(self):
        self.assertEqual(self.run_test("#[test] fn finds_it() { assert_eq!(app::n(), 3); }"), "fails")

    def test_a_passing_test_passes(self):
        self.assertEqual(self.run_test("#[test] fn finds_it() { assert_eq!(app::n(), 4); }"), "passes")

    def test_a_test_that_does_not_build_proves_nothing(self):
        self.assertEqual(self.run_test("#[test] fn finds_it() { app::gone(); }"), "broken")

    def test_a_test_that_is_not_there_proves_nothing(self):
        self.assertEqual(self.run_test("#[test] fn other() { panic!() }"), "broken")

    def test_a_test_that_fails_even_once_fails(self):
        count = self.repo / "count"
        code = f"""#[test] fn finds_it() {{
            let first = !std::path::Path::new({str(count)!r}).exists();
            std::fs::write({str(count)!r}, "x").unwrap();
            assert!(!first);
        }}""".replace("'", '"')
        self.assertEqual(self.run_test(code), "fails")

    def test_a_test_that_kills_the_program_or_never_ends_fails(self):
        self.assertEqual(self.run_test("#[test] fn finds_it() { std::process::abort() }"), "fails")
        with mock.patch.object(prove, "TEST_SECONDS", 2):
            self.assertEqual(self.run_test("#[test] fn finds_it() { loop { std::thread::yield_now() } }"), "fails")

    def test_a_run_that_could_not_start_is_no_result(self):
        manifest = self.repo / "app/Cargo.toml"
        self.addCleanup(manifest.write_text, manifest.read_text())
        manifest.write_text(MANIFEST + '[dependencies]\nmissing = { path = "../missing" }\n')
        with self.assertRaises(prove.NoResult):
            self.run_test("#[test] fn finds_it() { panic!() }")

    def test_a_name_that_is_not_a_name_proves_nothing(self):
        self.assertEqual(self.run_test("#[test] fn finds_it() { panic!() }", name="../../x"), "broken")

    def test_nothing_is_left_behind(self):
        self.run_test("#[test] fn finds_it() { panic!() }")
        self.assertEqual([file.name for file in (self.repo / "app/tests").iterdir()], ["mine.rs"])


class QuoteProof(unittest.TestCase):
    RULES = "1. The page has one button.\n2. The key never appears\n   in the log."
    ADDED = {"app/src/lib.rs": ['    eprintln!("{key}");']}

    def quoted(self, line='eprintln!("{key}");', rule="The key never appears in the log.", file="app/src/lib.rs"):
        return prove.quoted(finding("none", line_text=line, rule=rule, file=file), self.ADDED, self.RULES)

    def test_a_real_line_and_a_real_rule_count(self):
        self.assertTrue(self.quoted())

    def test_a_line_copied_with_the_mark_of_the_diff_counts(self):
        self.assertTrue(self.quoted(line='+    eprintln!("{key}");'))

    def test_anything_else_does_not(self):
        for change in [{"line": "other();"}, {"line": ""}, {"rule": "Buttons are blue and round."}, {"rule": ""}, {"rule": "The key"},
                       {"file": "app/src/other.rs"}]:
            with self.subTest(change):
                self.assertFalse(self.quoted(**change))


class Prove(unittest.TestCase):
    """Which way of proving is used, with the runs themselves replaced."""

    def prove(self, item, outcomes=(), quote=False):
        outcomes = iter(outcomes)
        return prove.prove(item, lambda *_: (next(outcomes), "output"), lambda *_: quote)

    def test_a_failing_test_proves_and_says_how_it_was_before(self):
        proof = self.prove(finding(), ["fails", "passes"])
        self.assertEqual(proof, {"outcome": "fails", "how": "test", "output": "output", "before": "passes", "ask": True})

    def test_only_a_passing_test_settles_a_finding(self):
        self.assertFalse(self.prove(finding(), ["passes"])["ask"])

    def test_a_finding_whose_test_never_ran_goes_to_the_second_reviewer(self):
        proof = self.prove(finding(), ["broken"])
        self.assertEqual(proof, {"outcome": "broken", "how": None, "output": "output", "before": None, "ask": True})

    def test_a_quote_counts_only_without_a_test(self):
        self.assertEqual(self.prove(finding("none"), quote=True)["how"], "quote")
        self.assertFalse(self.prove(finding("rust"), ["passes"], quote=True)["ask"])

    def test_a_wrong_quote_goes_to_the_second_reviewer_and_is_not_called_a_proof(self):
        proof = self.prove(finding("none"), quote=False)
        self.assertEqual((proof["how"], proof["ask"]), (None, True))

    def test_an_earlier_finding_is_settled_only_by_its_test_passing(self):
        earlier = {"reviewer": "earlier"}
        self.assertFalse(self.prove(finding(**earlier), ["passes"])["ask"])
        for outcome in ("fails", "broken"):
            self.assertTrue(self.prove(finding(**earlier), [outcome, "passes"])["ask"], outcome)
        for quote in (True, False):
            self.assertTrue(self.prove(finding("none", **earlier), quote=quote)["ask"])


class EditedTests(unittest.TestCase):
    def test_everything_the_scripts_noticed_is_one_question_for_the_second_reviewer(self):
        [found] = prove.edited_tests(["It removes a test: `a`"], ["Tests from before this change fail on it: b"])
        self.assertIn("removes a test", found["why"])
        self.assertIn("fail on it: b", found["why"])
        proof = prove.prove(found, self.fail, lambda each: prove.quoted(each, {}, "rules"))
        self.assertEqual((found["reviewer"], proof["ask"], proof["how"]), ("script", True, None))

    def test_no_edited_test_is_no_question(self):
        self.assertEqual(prove.edited_tests([], []), [])


class BrowserProof(unittest.TestCase):
    def run_test(self, **ended):
        with mock.patch.object(prove.subprocess, "run", **ended):
            return prove.browser_test({"browser": "image"}, finding("browser"))[0]

    def test_only_the_scripts_own_ending_is_a_result(self):
        for code, outcome in [(3, "fails"), (0, "passes"), (1, "broken")]:
            self.assertEqual(self.run_test(return_value=mock.Mock(returncode=code, stdout="")), outcome)
        # 2: it couldn't sign in, so it never got to the script.
        for code in (2, 125):
            with self.assertRaises(prove.NoResult):
                self.run_test(return_value=mock.Mock(returncode=code, stdout="docker: no such image"))

    def test_a_script_that_never_ends_is_broken(self):
        self.assertEqual(self.run_test(side_effect=subprocess.TimeoutExpired("docker", 1)), "broken")

    def test_every_script_gets_a_fresh_app(self):
        # What one script leaves behind, such as a profile or five wrong passwords, must not decide about the next.
        with mock.patch.object(prove.running_app, "running") as running, mock.patch.object(prove, "browser_test", return_value=("fails", "")) as tried:
            for _ in range(2):
                self.assertEqual(prove.run_test("repo", "before", {"browser": "image"}, finding("browser"), False), ("fails", ""))
            self.assertEqual((running.call_count, tried.call_count), (2, 2))
            self.assertEqual(prove.run_test("repo", "before", {"browser": "image"}, finding("browser"), True), ("unknown", ""))
            self.assertEqual(running.call_count, 2)


if __name__ == "__main__":
    unittest.main()
