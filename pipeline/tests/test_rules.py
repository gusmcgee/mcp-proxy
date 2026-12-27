import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).parents[1]
sys.path.insert(0, str(ROOT))
import rules
from rules import Change, File

CONFIG = json.loads((ROOT / "config.json").read_text())
APP = "placeholder/src/lib.rs"
EXAMPLES = "placeholder/tests/examples.rs"
TESTS = "placeholder/tests/random.rs"
LIST = "placeholder/not-built-yet.txt"
CHECKS = [{"name": "tests", "run": ["x"]}]


def change(*files, **more):
    """A small change to the app that belongs to an open issue, unless told otherwise."""
    options = {
        "files": list(files) or [File(APP, added=["fn small() {}"])],
        "body": "Part of #7",
        "issues": {7: "open, no examples"},
        "old_list": ["examples::empty_box"],
        "new_list": ["examples::empty_box"],
        "old_checks": CHECKS,
        "new_checks": CHECKS,
        **more,
    }
    return Change(**options)


class Case(unittest.TestCase):
    def judge(self, *files, **more):
        return rules.judge(change(*files, **more), CONFIG)

    def assert_clean(self, verdict):
        self.assertEqual((verdict["blocked"], verdict["ask"]), ([], []))

    def assert_blocked(self, verdict, text):
        self.assertIn(text, " / ".join(verdict["blocked"]))

    def assert_asks(self, verdict, text):
        self.assertEqual(verdict["blocked"], [])
        self.assertIn(text, " / ".join(verdict["ask"]))


class Size(Case):
    def test_500_lines_are_fine(self):
        self.assert_clean(self.judge(File(APP, added=["x"] * 400, removed=["y"] * 100)))

    def test_501_lines_are_too_many(self):
        self.assert_blocked(self.judge(File(APP, added=["x"] * 401, removed=["y"] * 100)), "501 changed lines")

    def test_tests_and_lockfiles_do_not_count(self):
        verdict = self.judge(File(APP, added=["x"]), File(TESTS, added=["x"] * 600), File("placeholder/Cargo.lock", added=["x"] * 900))
        self.assertEqual(verdict["blocked"], [])


class Issue(Case):
    def test_an_open_issue_is_fine(self):
        self.assert_clean(self.judge())

    def test_no_issue_is_blocked(self):
        self.assert_blocked(self.judge(body="A nice change"), "names no issue")

    def test_an_empty_description_is_blocked(self):
        self.assert_blocked(self.judge(body=None), "names no issue")

    def test_an_issue_that_is_not_open_is_blocked(self):
        self.assert_blocked(self.judge(issues={7: None}), "#7 isn't an open issue")

    def test_not_needed_when_gus_decides_anyway(self):
        verdict = self.judge(File("CLAUDE.md", added=["x"]), body="")
        self.assertEqual(verdict["blocked"], [])

    def test_closing_with_an_example_still_unbuilt_is_blocked(self):
        verdict = self.judge(body="Closes #7", issues={7: "Examples: `examples::empty_box`"})
        self.assert_blocked(verdict, "examples::empty_box isn't built yet")

    def test_every_word_github_closes_with_counts(self):
        for word in ["close", "Fixes", "resolved"]:
            verdict = self.judge(body=f"{word} #7", issues={7: "`examples::empty_box`"})
            self.assert_blocked(verdict, "isn't built yet")

    def test_the_last_example_must_close_the_issue(self):
        files = [File(APP, added=["x"]), File(LIST, removed=["examples::empty_box"])]
        issues = {7: "`examples::empty_box`"}
        self.assert_blocked(self.judge(*files, issues=issues, new_list=[]), "write `Closes #7`")
        self.assert_clean(self.judge(*files, issues=issues, new_list=[], body="Closes #7"))


class Examples(Case):
    def test_building_an_example_is_fine(self):
        self.assert_clean(self.judge(File(APP, added=["x"]), File(LIST, removed=["examples::empty_box"]), new_list=[]))

    def test_changing_examples_asks(self):
        verdict = self.judge(File(EXAMPLES, added=["async fn new_one() {"]))
        self.assert_asks(verdict, "approved examples")

    def test_changing_examples_with_app_code_is_blocked(self):
        verdict = self.judge(File(APP, added=["x"]), File(EXAMPLES, added=["x"]))
        self.assert_blocked(verdict, "approved examples and app code")

    def test_moving_the_examples_away_counts_as_changing_them(self):
        verdict = self.judge(File(APP, added=["x"]), File("placeholder/tests/other.rs", old_path=EXAMPLES, status="R"))
        self.assert_blocked(verdict, "approved examples and app code")

    def test_an_existing_test_may_not_go_back_on_the_list(self):
        verdict = self.judge(File(LIST, added=["examples::one_word"]), new_list=["examples::empty_box", "examples::one_word"])
        self.assert_blocked(verdict, "examples::one_word can't go back")

    def test_a_new_example_may_be_listed(self):
        verdict = self.judge(
            File(EXAMPLES, added=["#[tokio::test]", "async fn long_text() {"]),
            File(LIST, added=["examples::long_text"]),
            new_list=["examples::empty_box", "examples::long_text"],
        )
        self.assert_asks(verdict, "approved examples")


class Protected(Case):
    def test_the_pipeline_and_the_design_ask(self):
        for path in [".github/workflows/ci.yml", "pipeline/rules.py", ".claude/skills/x/SKILL.md", "CLAUDE.md",
                     "placeholder/DESIGN.md", "placeholder/clippy.toml"]:
            with self.subTest(path):
                self.assert_asks(self.judge(File(path, added=["x"])), path)

    def test_moving_a_protected_file_away_asks(self):
        self.assert_asks(self.judge(File("old.py", old_path="pipeline/rules.py", status="R")), "pipeline/rules.py")

    def test_adding_a_check_is_free(self):
        verdict = self.judge(File(CONFIG["checks"], added=["x"]), new_checks=[{"name": "more", "run": ["y"]}, *CHECKS])
        self.assertEqual(verdict["ask"], [])

    def test_changing_a_check_asks(self):
        for new in [[], [{"name": "tests", "run": ["true"]}], None]:
            with self.subTest(new):
                self.assert_asks(self.judge(File(CONFIG["checks"], added=["x"]), new_checks=new), "existing check")

    def test_a_link_to_another_file_is_blocked(self):
        self.assert_blocked(self.judge(File("placeholder/notes", added=["/etc"], link=True)), "is a link")


class WeakenedTests(Case):
    def test_adding_a_test_is_fine(self):
        self.assert_clean(self.judge(File(TESTS, added=["#[test]", "fn more() {", "assert_eq!(1, 1);", "}"])))

    def test_deleting_a_test_file_asks(self):
        self.assert_asks(self.judge(File(TESTS, status="D", removed=["fn x() {}"])), "deletes the test file")

    def test_moving_a_test_file_is_fine(self):
        self.assert_clean(self.judge(File("placeholder/tests/any.rs", old_path=TESTS, status="R")))

    def test_deleting_a_test_asks(self):
        verdict = self.judge(File(TESTS, removed=["#[tokio::test]", "async fn gone() {", "}"]))
        self.assert_asks(verdict, "removes a test")

    def test_loosening_an_assertion_asks(self):
        verdict = self.judge(File(TESTS, removed=["    assert_eq!(n, 3);"], added=["    assert!(n > 0);"]))
        self.assert_asks(verdict, "assert_eq!(n,3)")

    def test_changing_one_line_of_a_long_assertion_asks(self):
        text = 'fn x() {\n    assert_eq!(\n        say(")"),\n        "%s"\n    );\n}'
        for old, new in [("3 words", "4 words"), ("3 words", "3  words")]:
            with self.subTest(new):
                verdict = self.judge(File(TESTS, before=text % old, after=text % new))
                self.assert_asks(verdict, "3 words")

    def test_changing_what_is_expected_in_a_script_asks(self):
        verdict = self.judge(File("placeholder/tests/a.ts", before="expect(n).toBe(3);", after="expect(n).toBeTruthy();"))
        self.assert_asks(verdict, "expect(n).toBe(3)")

    def test_reformatting_an_assertion_is_fine(self):
        verdict = self.judge(File(TESTS, before='assert_eq!(n, "a b");', after='assert_eq!(\n    n,\n    "a b",\n);'))
        self.assert_clean(verdict)

    def test_moving_an_assertion_is_fine(self):
        verdict = self.judge(File(TESTS, removed=["  assert_eq!(n, 3);"], added=["      assert_eq!(n, 3);"]))
        self.assert_clean(verdict)

    def test_tests_inside_app_files_count_too(self):
        self.assert_asks(self.judge(File(APP, removed=["assert_eq!(add(1), 2);"])), "add(1)")

    def test_switching_a_test_off_asks(self):
        for line in ["#[ignore]", "#[ignore = \"slow\"]", "#[cfg_attr(ci, ignore)]", "#[cfg(not(ci))]", "test.skip('x', () => {})",
                     "it.only('x', () => {})", "test.fixme('x')", "retries: 2", "@unittest.skip('x')"]:
            with self.subTest(line):
                self.assert_asks(self.judge(File(TESTS, added=[line])), "switches off or loosens")

    def test_the_same_words_in_app_code_are_fine(self):
        self.assert_clean(self.judge(File(APP, added=["#[cfg(unix)]", "let retries = 3;"])))

    def test_an_ignored_test_in_an_app_file_asks(self):
        self.assert_asks(self.judge(File(APP, added=["#[ignore]"])), "switches off or loosens")


class StoredData(Case):
    def test_adding_a_column_is_fine(self):
        self.assert_clean(self.judge(File("db/migrations/2.sql", added=["ALTER TABLE a ADD COLUMN b text;"])))

    def test_deleting_data_asks(self):
        for line in ["DROP TABLE a;", "alter table a drop column b;", "DELETE FROM a;", "truncate a;"]:
            with self.subTest(line):
                self.assert_asks(self.judge(File("db/migrations/2.sql", added=[line])), "deletes stored data")


class Reviewers(Case):
    def reviewers(self, *files, **more):
        return self.judge(*files, **more)["reviewers"]

    def test_code_always_runs(self):
        self.assertEqual(self.reviewers(File("README.md", added=["hello"])), ["code"])
        self.assertEqual(self.reviewers(File(APP, added=["let words = 1;"])), ["code"])

    def test_security_runs_for_risky_files_and_words(self):
        for file in [File("placeholder/Cargo.toml", added=["x"]), File("a/Cargo.lock", added=["x"]), File("placeholder/Dockerfile"),
                     File(APP, added=['eprintln!("{:?}", app.key);']), File(APP, removed=["check_auth(&headers)?;"])]:
            with self.subTest(file):
                self.assertEqual(self.reviewers(file), ["code", "security"])

    def test_security_ignores_words_in_docs(self):
        self.assertEqual(self.reviewers(File("README.md", added=["the key"])), ["code"])

    def test_validator_runs_for_screens_and_newly_built_examples(self):
        self.assertIn("validator", self.reviewers(File("placeholder/src/page.html", added=["<p>"])))
        self.assertIn("validator", self.reviewers(File(LIST, removed=["examples::empty_box"]), new_list=[]))
        self.assertNotIn("validator", self.reviewers(File(APP, added=["x"])))


class Load(unittest.TestCase):
    """Reading a change out of a real git repository."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.repo = Path(folder.name)
        self.git("init", "-q", "-b", "main")
        self.write(LIST, "# why\nexamples::empty_box\n")
        self.write(CONFIG["checks"], json.dumps(CHECKS))
        self.write(APP, "one\ntwo\nthree\nfour\nfive\n")
        self.write("gone.txt", "bye\n")
        self.base = self.commit()

    def git(self, *args):
        done = subprocess.run(
            ["git", "-C", self.repo, "-c", "user.name=t", "-c", "user.email=t@example.com", *args],
            check=True, capture_output=True, text=True,
        )
        return done.stdout.strip()

    def write(self, path, text):
        file = self.repo / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def commit(self):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "x")
        return self.git("rev-parse", "HEAD")

    def load(self):
        return rules.load(self.repo, self.base, self.commit(), CONFIG, "body", {})

    def test_reads_files_lines_and_lists(self):
        self.write(APP, "one\n2\nthree\nfour\nfive\n")
        self.write(LIST, "# why\n")
        (self.repo / "gone.txt").unlink()
        loaded = self.load()
        files = {file.path: file for file in loaded.files}
        self.assertEqual((files[APP].added, files[APP].removed), (["2"], ["two"]))
        self.assertEqual((files["gone.txt"].status, files["gone.txt"].removed), ("D", ["bye"]))
        self.assertEqual((loaded.old_list, loaded.new_list), (["examples::empty_box"], []))
        self.assertEqual(loaded.new_checks, CHECKS)

    def test_reads_moves_links_and_odd_names(self):
        self.git("mv", APP, "placeholder/src/moved.rs")
        (self.repo / "link").symlink_to("/etc/hosts")
        self.write('odd "näme"\t.txt', "x\n")
        files = {file.path: file for file in self.load().files}
        self.assertEqual(files["placeholder/src/moved.rs"].old_path, APP)
        self.assertTrue(files["link"].link)
        self.assertEqual(files['odd "näme"\t.txt'].added, ["x"])

    def test_lines_that_look_like_diff_headers_are_just_lines(self):
        self.write(APP, "one\ntwo\nthree\nfour\nfive\n++ b/x\n-- y\n")
        files = {file.path: file for file in self.load().files}
        self.assertEqual(files[APP].added, ["++ b/x", "-- y"])

    def test_checks_that_are_not_json_are_none(self):
        self.write(CONFIG["checks"], "oops")
        self.assertIsNone(self.load().new_checks)

    def test_only_the_branchs_own_changes_count(self):
        self.git("switch", "-q", "-c", "work")
        self.write("mine.txt", "x\n")
        head = self.commit()
        self.git("switch", "-q", "main")
        self.write("theirs.txt", "x\n")
        base = self.commit()
        loaded = rules.load(self.repo, base, head, CONFIG, "", {})
        self.assertEqual([file.path for file in loaded.files], ["mine.txt"])

    def test_the_patch_id_survives_an_update_but_not_an_edit(self):
        self.git("switch", "-q", "-c", "work")
        self.write(APP, "one\ntwo\nthree\nfour\nFIVE\n")
        first = self.commit()
        before = rules.patch_id(self.repo, self.base, first)
        self.git("switch", "-q", "main")
        self.write("theirs.txt", "x\n")
        base = self.commit()
        self.git("switch", "-q", "work")
        self.git("merge", "-q", "--no-edit", "main")
        self.assertEqual(rules.patch_id(self.repo, base, self.git("rev-parse", "HEAD")), before)
        self.write(APP, "one\ntwo\nthree\nfour\nFIVE \n")
        self.assertNotEqual(rules.patch_id(self.repo, base, self.commit()), before)


if __name__ == "__main__":
    unittest.main()
