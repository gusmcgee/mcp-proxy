import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1]))
import prove

CONFIG = {"projects": [{"folder": "app", "tests": "app/tests"}], "design": ["DESIGN.md"]}
MANIFEST = '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2024"\n'


def finding(kind="rust", code="", name="finds_it", **more):
    return {"title": "t", "why": "w", "file": "app/src/lib.rs", "line_text": "", "rule": "",
            "test": {"kind": kind, "name": name, "code": code}, **more}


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

    def test_a_test_that_only_fails_sometimes_proves_nothing(self):
        count = self.repo / "count"
        code = f"""#[test] fn finds_it() {{
            let first = !std::path::Path::new({str(count)!r}).exists();
            std::fs::write({str(count)!r}, "x").unwrap();
            assert!(!first);
        }}""".replace("'", '"')
        self.assertEqual(self.run_test(code), "broken")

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
        self.assertEqual(self.prove(finding(), ["fails", "passes"]), {"proven": True, "how": "test", "output": "output", "before": "passes"})

    def test_a_passing_or_broken_test_does_not(self):
        for outcome in ("passes", "broken"):
            self.assertFalse(self.prove(finding(), [outcome])["proven"])

    def test_a_quote_counts_only_without_a_test(self):
        self.assertEqual(self.prove(finding("none"), quote=True)["how"], "quote")
        self.assertFalse(self.prove(finding("none"), quote=False)["proven"])
        self.assertFalse(self.prove(finding("rust"), ["passes"], quote=True)["proven"])


if __name__ == "__main__":
    unittest.main()
