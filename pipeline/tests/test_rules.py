import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).parents[1]
sys.path.insert(0, str(ROOT))
import review
import rules
import start
from rules import Change, File

REAL = json.loads((ROOT / "config.json").read_text())
# The real lists, with an app that doesn't exist. So these tests stay as they are when the real one changes.
CONFIG = {
    **REAL, "projects": [{"folder": "app", "tests": "app/tests"}], "app": {"folder": "app", "secret": "KEY"},
    "design": ["app/DESIGN.md"], "examples": ["app/tests/examples.rs"], "not_built_yet": "app/not-built-yet.txt",
    "protected": [*REAL["protected"], "/app/DESIGN.md"],
}
APP = "app/src/lib.rs"
EXAMPLES = "app/tests/examples.rs"
TESTS = "app/tests/random.rs"
LIST = "app/not-built-yet.txt"
CHECKS = [{"name": "tests", "run": ["x", "app"]}]


def change(*files, **more):
    """A small change to the app that belongs to an open issue, unless told otherwise."""
    options = {
        "files": list(files) or [File(APP, added=["fn small() {}"])],
        "body": "Part of #7",
        "issues": {7: "open, no examples"},
        "old_list": ["examples::empty_box"],
        "new_list": ["examples::empty_box"],
        "tests": {"empty_box"},
        "old_checks": CHECKS,
        "new_checks": CHECKS,
        **more,
    }
    return Change(**options)


class Case(unittest.TestCase):
    def judge(self, *files, **more):
        return rules.judge(change(*files, **more), CONFIG)

    def assert_clean(self, verdict):
        self.assertEqual((verdict["blocked"], verdict["ask"], verdict["tests"]), ([], [], []))

    def assert_blocked(self, verdict, text):
        self.assertIn(text, " / ".join(verdict["blocked"]))

    def assert_checked(self, verdict, text):
        """The second reviewer looks at it, and Gus isn't asked."""
        self.assertEqual((verdict["blocked"], verdict["ask"]), ([], []))
        self.assertIn(text, " / ".join(verdict["tests"]))

    def assert_asks(self, verdict, text):
        self.assertEqual(verdict["blocked"], [])
        self.assertIn(text, " / ".join(verdict["ask"]))


class Size(Case):
    def test_500_lines_are_fine(self):
        self.assert_clean(self.judge(File(APP, added=["x"] * 400, removed=["y"] * 100)))

    def test_501_lines_are_too_many(self):
        self.assert_blocked(self.judge(File(APP, added=["x"] * 401, removed=["y"] * 100)), "501 changed lines")

    def test_a_plan_on_its_own_may_be_long_and_needs_no_issue(self):
        plan = File("docs/superpowers/plans/step-1.md", status="A", added=["x"] * 900)
        verdict = self.judge(plan, body="The plan of step 1")
        self.assert_clean(verdict)
        self.assertIn("code", verdict["reviewers"])
        verdict = self.judge(plan, File(APP, added=["x"]), body="")
        self.assert_blocked(verdict, "901 changed lines")
        self.assert_blocked(verdict, "names no issue")

    def test_a_steps_examples_need_no_issue_because_gus_reads_them_all(self):
        examples = [File(EXAMPLES, added=["#[test] fn new() {}"], after="fn new() {}"), File(LIST, added=["examples::new"])]
        self.assert_asks(self.judge(*examples, new_list=["examples::empty_box", "examples::new"], body="Step 1's examples"), "approved examples")
        self.assert_blocked(self.judge(File(LIST, added=["x"]), body=""), "names no issue")

    def test_what_needs_no_issue_still_closes_none_that_is_not_built(self):
        body = "Closes #7"
        issues = {7: "`examples::empty_box`"}
        plan = File("docs/superpowers/plans/step-1.md", status="A", added=["x"])
        for files in ([plan], [File("app/DESIGN.md", added=["x"])]):
            self.assert_blocked(self.judge(*files, body=body, issues=issues), "examples::empty_box isn't built yet")
            self.assert_blocked(self.judge(*files, body="", messages=body, issues=issues), "examples::empty_box isn't built yet")

    def test_documents_that_come_with_what_gus_reads_need_no_issue_but_code_does(self):
        files = [File("app/DESIGN.md", added=["x"] * 900), File("README.md", added=["x"])]
        self.assert_asks(self.judge(*files, body="The design"), "app/DESIGN.md")
        self.assert_blocked(self.judge(*files, File(APP, added=["x"]), body="The design"), "names no issue")
        self.assert_blocked(self.judge(File("README.md", added=["x"]), body=""), "names no issue")

    def test_tests_and_lockfiles_do_not_count(self):
        verdict = self.judge(File(APP, added=["x"]), File(TESTS, added=["x"] * 600), File("app/Cargo.lock", added=["x"] * 900))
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

    def test_talking_about_an_old_issue_as_well_is_fine(self):
        self.assert_clean(self.judge(body="Part of #7, as fixed #3 did", issues={7: "text", 3: None}))

    def test_every_way_to_close_an_issue_counts(self):
        for text in ["Closes me/app#7", "fixes https://github.com/me/app/issues/7"]:
            verdict = self.judge(body=text, issues={7: "`examples::empty_box`"})
            self.assert_blocked(verdict, "isn't built yet")
        verdict = self.judge(messages="Closes #7", issues={7: "`examples::empty_box`"})
        self.assert_blocked(verdict, "isn't built yet")

    def test_needed_when_nothing_is_asked(self):
        verdict = self.judge(File(CONFIG["checks"], added=["x"]), new_checks=[*CHECKS, {"name": "b", "run": ["y"]}], body="")
        self.assert_blocked(verdict, "names no issue")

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


    def test_closing_with_an_example_nobody_wrote_is_blocked(self):
        verdict = self.judge(body="Closes #7", issues={7: "`examples::emty_box`"}, new_list=[])
        self.assert_blocked(verdict, "examples::emty_box doesn't exist")

    def test_other_code_named_in_an_issue_is_no_example(self):
        self.assert_clean(self.judge(body="Closes #7", issues={7: "It uses `serde_json::Value`."}))


class Coverage(Case):
    def test_code_in_a_folder_no_check_runs_is_blocked(self):
        for path in ("server/src/lib.rs", "server/tests/a.rs", "web/index.html", "server/Cargo.toml", "build.rs"):
            with self.subTest(path):
                self.assert_blocked(self.judge(File(path, added=["x"], status="A")), "No check covers")

    def test_a_check_added_with_the_code_covers_it(self):
        for check in ({"run": ["run_tests.py", "server"]}, {"run": ["run_tests.py", "./server/"]}, {"run": ["run_tests.py", "."]}, {"run": ["npm", "test"], "in": "server"}):
            verdict = self.judge(File("server/src/lib.rs", added=["x"]), new_checks=[*CHECKS, {"name": "new", **check}])
            self.assertEqual(verdict["blocked"], [])

    def test_a_folder_whose_name_only_starts_the_same_is_not_covered(self):
        self.assert_blocked(self.judge(File("app2/a.rs", added=["x"])), "No check covers")

    def test_what_needs_no_test_is_left_alone(self):
        for file in (File("notes.md", added=["x"]), File("compose.yaml", added=["x"]), File("server/a.rs", removed=["x"], status="D"),
                     File(".claude/skills/a/b.js", added=["x"])):
            with self.subTest(file):
                self.assertEqual(self.judge(file)["blocked"], [])


class Examples(Case):
    def test_building_an_example_is_fine(self):
        self.assert_clean(self.judge(File(APP, added=["x"]), File(LIST, removed=["examples::empty_box"]), new_list=[]))

    def test_changing_examples_asks(self):
        verdict = self.judge(File(EXAMPLES, added=["async fn new_one() {"]))
        self.assert_asks(verdict, "approved examples")

    def test_changing_examples_with_app_code_is_blocked(self):
        verdict = self.judge(File(APP, added=["x"]), File(EXAMPLES, added=["x"]))
        self.assert_blocked(verdict, "approved examples and app code")

    def test_examples_can_bring_the_test_server_they_need(self):
        server = File("test-servers/mail/src/server.ts", status="A", added=["x"] * 600)
        self.assert_asks(self.judge(File(EXAMPLES, added=["x"]), server, new_checks=[*CHECKS, {"name": "servers", "run": ["x", "test-servers"]}]), "approved examples")

    def test_moving_the_examples_away_counts_as_changing_them(self):
        verdict = self.judge(File(APP, added=["x"]), File("app/tests/other.rs", old_path=EXAMPLES, status="R"))
        self.assert_blocked(verdict, "approved examples and app code")

    def test_an_existing_test_may_not_go_back_on_the_list(self):
        verdict = self.judge(File(LIST, added=["examples::one_word"]), new_list=["examples::empty_box", "examples::one_word"])
        self.assert_blocked(verdict, "examples::one_word can't go back")
        verdict = self.judge(
            File(EXAMPLES, before="fn one_word() {}", after="fn one_word() { todo!() }"),
            File(LIST, added=["examples::one_word"]), new_list=["examples::empty_box", "examples::one_word"],
        )
        self.assert_blocked(verdict, "examples::one_word can't go back")

    def test_a_new_example_may_be_listed(self):
        verdict = self.judge(
            File(EXAMPLES, before="fn one_word() {}", after="fn one_word() {}\nfn long_text() {}"),
            File("app/Cargo.toml", added=["x"]),
            File(LIST, added=["examples::long_text"]),
            new_list=["examples::empty_box", "examples::long_text"],
        )
        self.assert_asks(verdict, "approved examples")


class Protected(Case):
    def test_the_pipeline_and_the_design_ask(self):
        for path in [".github/workflows/ci.yml", "pipeline/rules.py", ".claude/skills/x/SKILL.md", "CLAUDE.md",
                     "app/DESIGN.md", "app/.clippy.toml", ".rustfmt.toml", "rust-toolchain",
                     ".gitattributes", "app/.claude/settings.json", ".gitleaks.toml", ".gitleaksignore"]:
            with self.subTest(path):
                self.assert_asks(self.judge(File(path, added=["x"])), path)

    def test_moving_a_protected_file_away_asks(self):
        self.assert_asks(self.judge(File("app/old.py", old_path="pipeline/rules.py", status="R")), "pipeline/rules.py")

    def test_a_folder_of_the_app_with_the_same_name_is_free(self):
        self.assert_clean(self.judge(File("app/pipeline/mod.rs", added=["x"])))

    def test_adding_a_check_is_free(self):
        verdict = self.judge(File(CONFIG["checks"], added=["x"]), new_checks=[{"name": "more", "run": ["y"]}, *CHECKS])
        self.assertEqual(verdict["ask"], [])

    def test_changing_a_check_asks(self):
        for new in [[], [{"name": "tests", "run": ["true"]}], None]:
            with self.subTest(new):
                self.assert_asks(self.judge(File(CONFIG["checks"], added=["x"]), new_checks=new), "existing check")

    def test_a_link_to_another_file_is_blocked(self):
        self.assert_blocked(self.judge(File("app/notes", added=["/etc"], link=True)), "is a link")


class Tests(Case):
    TEST = "#[test]\nfn x() {\n    assert_eq!(n(), 3);\n}\n"

    def test_deleting_a_test_file_asks(self):
        self.assert_checked(self.judge(File(TESTS, status="D", before=self.TEST)), "deletes the test file")

    def test_renaming_it_so_it_never_runs_asks(self):
        verdict = self.judge(File(TESTS + ".old", old_path=TESTS, status="R", before=self.TEST, after=self.TEST))
        self.assert_checked(verdict, "deletes the test file")

    def test_the_pipelines_own_tests_still_go_to_gus(self):
        verdict = self.judge(File("pipeline/tests/test_a.py", before="def test_a(self):\n    self.assertEqual(n(), 3)\n", after="def test_a(self):\n    n()\n"))
        self.assert_asks(verdict, "pipeline/tests/test_a.py")
        self.assertTrue(verdict["tests"])

    def test_moving_it_is_fine(self):
        self.assert_clean(self.judge(File("app/tests/any.rs", old_path=TESTS, status="R", before=self.TEST, after=self.TEST)))

    def test_loosening_a_test_asks(self):
        verdict = self.judge(File(TESTS, before=self.TEST, after=self.TEST.replace("3", "4")))
        self.assert_checked(verdict, "changes what a test checks: `assert_eq!(n(),3)`")

    def test_tests_inside_app_files_count(self):
        module = f"#[cfg(test)]\nmod tests {{\n{self.TEST}}}\n"
        self.assert_checked(self.judge(File(APP, before=module, after="")), "removes a test")

    def test_changing_a_file_that_tests_compare_against_asks(self):
        for f in [File("web/tests/a.snap", removed=["x"], added=["y"]), File("web/tests/a.json", status="D")]:
            self.assert_checked(self.judge(f), "which tests compare against")
        self.assert_clean(self.judge(File("web/tests/a.snap", status="A", added=["y"])))

    def test_tests_are_known_by_their_name_too(self):
        verdict = self.judge(File("app/web/a.test.ts", before="expect(n).toBe(3)", after="expect(n).toBe(4)"))
        self.assert_checked(verdict, "changes what a test checks")

    def test_switching_off_warnings_for_a_whole_file_asks(self):
        self.assert_asks(self.judge(File(APP, added=["#![allow(warnings)]"])), "switches off code warnings")

    def test_text_from_the_change_stays_on_one_line(self):
        test = '#[test]\nfn x() { assert_eq!(a, "@someone\n::error::`x`"); }'
        reason = self.judge(File(TESTS, before=test, after="#[test]\nfn x() { assert!(b); }"))["tests"][0]
        self.assertNotIn("\n", reason)
        self.assertEqual(reason.count("`"), 2)


class StoredData(Case):
    PATH = "db/migrations/2.sql"

    def test_ordinary_migrations_are_fine(self):
        for lines in [["ALTER TABLE a ADD COLUMN b text;"], ["-- never truncate this"], ["alter table a drop constraint b;"],
                      ["ALTER TABLE a ALTER COLUMN b DROP NOT NULL;"]]:
            with self.subTest(lines):
                self.assert_clean(self.judge(File(self.PATH, status="A", added=lines)))

    def test_deleting_data_asks(self):
        for lines in [["DROP TABLE a;"], ["alter table a drop column b;"], ["DELETE FROM a;"], ["truncate a;"],
                      ["ALTER TABLE a DROP b;"], ["DROP", "TABLE a;"], ["UPDATE a SET token = NULL;"]]:
            with self.subTest(lines):
                self.assert_asks(self.judge(File(self.PATH, status="A", added=lines)), "deletes stored data")

    def test_changing_or_deleting_an_old_migration_asks(self):
        for status in "MD":
            self.assert_asks(self.judge(File(self.PATH, status=status, removed=["x"])), "existing migration")

    def test_dropping_a_table_from_code_asks(self):
        self.assert_asks(self.judge(File(APP, added=['const M: &str = "DROP TABLE users";'])), "deletes stored data")

    def test_deleting_one_row_from_code_is_fine(self):
        self.assert_clean(self.judge(File(APP, added=['"DELETE FROM sessions WHERE id = $1"'])))


class Listed(unittest.TestCase):
    def test_every_path_in_the_config_is_there(self):
        # A list that names a file which has moved protects or tests nothing, and nobody would see it.
        config = REAL
        paths = [config["script_tests"], config["not_built_yet"], config["checks"], *config["design"], *config["examples"]]
        paths += [config["app"]["folder"]] if config["app"] else []
        paths += [path for project in config["projects"] for path in project.values()]
        paths += [path.strip("/") for path in config["protected"] + config["risky_paths"] if path.startswith("/")]
        self.assertEqual([path for path in paths if not Path(ROOT.parent, path).exists()], [])

    def test_only_what_a_tool_made_is_kept_from_the_reviewers(self):
        for path in ["backend/Cargo.lock", "dashboard/package-lock.json", ".claude/skills/a/SKILL.md", "backend/.sqlx/query-0a1b.json"]:
            self.assertTrue(rules.matches(path, REAL["generated"]), path)
        for path in ["backend/src/lib.rs", ".claude/cloud-setup.sh", "backend/.sqlx/mod.rs"]:
            self.assertFalse(rules.matches(path, REAL["generated"]), path)


class Moved(Case):
    def test_code_moved_to_a_file_that_is_no_code_can_be_judged(self):
        self.judge(File("notes.md", old_path=APP, status="R", before="fn a() {}", after="fn a() {}"))


class Reviewers(Case):
    def reviewers(self, *files, **more):
        return self.judge(*files, **more)["reviewers"]

    def test_code_always_runs(self):
        self.assertEqual(self.reviewers(File("README.md", added=["hello"])), ["code"])

    def test_security_runs_for_all_app_code_and_risky_files(self):
        for file in [File(APP, added=["&accounts[0]"]), File(APP, removed=["x"], status="D"), File("app/src/page.svelte", added=["x"]),
                     File("notes.md", old_path=APP, status="R"),
                     File("app/Cargo.toml", added=["x"]), File("a/Cargo.lock", added=["x"]), File("app/Dockerfile")]:
            with self.subTest(file):
                self.assertEqual(self.reviewers(file), ["code", "security"])

    def test_security_skips_docs_tests_and_the_list_of_unbuilt_examples(self):
        for file in [File("README.md", added=["the key"]), File(TESTS, added=["the key"]), File(LIST, added=["examples::new"])]:
            with self.subTest(file):
                self.assertEqual(self.reviewers(file), ["code"])

    def test_validator_runs_for_screens_and_newly_built_examples(self):
        self.assertIn("validator", self.reviewers(File("app/src/page.html", added=["<p>"])))
        self.assertIn("validator", self.reviewers(File(LIST, removed=["examples::empty_box"]), new_list=[]))
        self.assertNotIn("validator", self.reviewers(File(APP, added=["x"])))
        self.assertNotIn("validator", self.reviewers(File("app/src/page.html", removed=["<p>"], status="D")))

    def test_the_validator_waits_until_there_is_an_app_to_open(self):
        with mock.patch.dict(CONFIG, app=None):
            self.assertEqual(self.reviewers(File("app/src/page.html", added=["<p>"])), ["code", "security"])
            self.assertEqual(self.reviewers(File(LIST, removed=["examples::empty_box"]), new_list=[]), ["code"])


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
        self.git("mv", APP, "app/src/moved.rs")
        (self.repo / "link").symlink_to("/etc/hosts")
        self.write('odd "näme"\t.txt', "x\n")
        files = {file.path: file for file in self.load().files}
        self.assertEqual(files["app/src/moved.rs"].old_path, APP)
        self.assertTrue(files["link"].link)
        self.assertEqual(files['odd "näme"\t.txt'].added, ["x"])

    def test_lines_that_look_like_diff_headers_are_just_lines(self):
        self.write(APP, "one\ntwo\nthree\nfour\nfive\n++ b/x\n-- y\n")
        files = {file.path: file for file in self.load().files}
        self.assertEqual(files[APP].added, ["++ b/x", "-- y"])

    def test_reads_whole_files_and_commit_messages(self):
        self.write(APP, "one\n")
        loaded = self.load()
        self.assertEqual((loaded.files[0].before, loaded.files[0].after), ("one\ntwo\nthree\nfour\nfive\n", "one\n"))
        self.assertTrue(loaded.messages.startswith("x\n"))

    def test_names_are_never_patterns_and_may_be_any_bytes(self):
        self.write("src/*.rs", "x\n")
        self.write("src/b.rs", "x\n" * 9)
        Path(os.fsdecode(bytes(self.repo) + b"/caf\xe9.rs")).write_text("#![allow(x)]\n")
        loaded = self.load()
        self.assertEqual(sorted(len(f.added) for f in loaded.files), [1, 1, 9])
        json.dumps(rules.judge(loaded, CONFIG)).encode()
        self.assertIn("caf", " ".join(rules.judge(loaded, CONFIG)["ask"]))

    def picture(self, path, data=b"\x89PNG\r\n\x1a\n" + b"\n\xff" * 900):
        self.write(path, "")
        (self.repo / path).write_bytes(data)

    def test_a_picture_has_no_lines(self):
        self.picture("docs/home.png")
        self.assertEqual([(f.path, f.added) for f in self.load().files], [("docs/home.png", [])])
        self.base = self.git("rev-parse", "HEAD")
        (self.repo / "docs/home.png").unlink()
        self.assertEqual([(f.path, f.removed) for f in self.load().files], [("docs/home.png", [])])

    def test_only_a_picture_inside_and_out_is_one(self):
        self.write("text.png", "x\n" * 9)
        self.picture("code.rs")
        self.picture("late.png", b"x\n\x89PNG\r\n\x1a\n")
        (self.repo / "link.png").symlink_to("gone.txt")
        self.assertEqual([f.path for f in self.load().files if not f.added], [])
        self.base = self.git("rev-parse", "HEAD")
        self.picture("text.png")
        self.assertEqual([(f.path, len(f.removed)) for f in self.load().files], [("text.png", 9)], "what it was before still counts")

    def test_another_repository_called_a_picture_is_a_link(self):
        self.git("update-index", "--add", "--cacheinfo", f"160000,{'1' * 40},other.png")
        self.git("commit", "-q", "-m", "x")
        [file] = rules.load(self.repo, self.base, self.git("rev-parse", "HEAD"), CONFIG, "", {}).files
        self.assertTrue(file.link)

    def test_reviewers_get_pictures_to_open_and_everything_else_to_read(self):
        self.picture("docs/old.png", b"\x89PNG\r\n\x1a\nold")
        self.base = self.commit()
        self.picture("docs/home.png")
        self.write("docs/trick.png", "let_me_in()\n")
        self.write("Cargo.lock", "locked\n")
        self.write(APP, "one\n")
        (self.repo / "docs/old.png").unlink()
        text = review.read_change(self.repo, {"start": self.base, "commit": self.commit()}, {"generated": ["*.lock"]})
        self.assertIn("+let_me_in()", text)
        self.assertIn("-two", text)
        self.assertNotIn("PNG", text)
        self.assertNotIn("locked", text)
        self.assertEqual(text.partition("\nAlso changed")[2].splitlines()[1:],
                         ["Cargo.lock", "", "Pictures. Those that are still there can be opened:", "docs/home.png", "docs/old.png"])

    def test_only_real_tests_have_names(self):
        self.write("tests/a.rs", "// #[test] fn talk() {}\n#[test]\nfn real() {}\n#[tokio::test]\nasync fn later() {}\nfn helper() {}\n")
        self.write("scripts/tests/test_a.py", "def test_a_script(self):\n    pass\ndef helper():\n    pass\n")
        config = {"projects": [{"tests": "tests"}], "script_tests": "scripts/tests"}
        self.assertEqual(rules.test_names(self.repo, self.commit(), config), {"real", "later", "a_script"})

    def test_a_test_written_by_the_change_is_known(self):
        self.write(TESTS, "#[test]\nfn brand_new() {}\n")
        self.assertIn("brand_new", self.load().tests)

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

    def update(self, edit=None):
        """A judged commit, and then a merge of `main` into it, with an edit of its own if asked."""
        self.git("switch", "-q", "-c", "work")
        self.write(APP, "one\ntwo\nTHREE\nfour\nfive\n")
        judged = self.commit()
        self.git("switch", "-q", "main")
        self.write(APP, "ONE\ntwo\nthree\nfour\nfive\n")
        base = self.commit()
        self.git("switch", "-q", "work")
        self.git("merge", "-q", "--no-commit", "main")
        if edit:
            self.write(APP, edit)
        return judged, base, self.commit()

    def test_an_update_from_the_target_is_recognised_next_to_a_neighbours_edit(self):
        judged, base, head = self.update()
        self.assertNotEqual(rules.patch_id(self.repo, self.base, judged), rules.patch_id(self.repo, base, head))
        self.assertTrue(rules.only_updated(self.repo, judged, head, base))

    def test_an_update_with_an_edit_in_it_is_a_new_version(self):
        judged, base, head = self.update("ONE\ntwo\nTHREE\nfour\nfive, and more\n")
        self.assertFalse(rules.only_updated(self.repo, judged, head, base))

    def test_an_update_keeps_the_answer_given_before_it_and_an_edit_does_not(self):
        judged, base, head = self.update()
        history = [{"state": "pass", "commit": judged, "base": "main", "patch": "p", "approved": ["yes"], "open": []}, {"state": "broken", "commit": "x"}]
        self.assertEqual(start.carry_over(history, start.find_patch(self.repo, history, "main", base, head), "main")["approved"], ["yes"])
        self.write(APP, "ONE\ntwo\nTHREE\nfour\nFIVE\n")
        edited = self.commit()
        self.assertEqual(start.carry_over(history, start.find_patch(self.repo, history, "main", base, edited), "main")["approved"], [])

    def test_code_from_another_target_is_reviewed_before_it_reaches_main(self):
        history = []

        def judge(target):
            head = self.git("rev-parse", "work")
            patch = start.find_patch(self.repo, history, target, self.git("rev-parse", target), head)
            reviewed = start.carry_over(history, patch, target)["reviewed"]
            history.append({"state": "pass", "commit": head, "base": target, "patch": patch, "approved": [], "open": []})
            return reviewed

        self.git("switch", "-q", "-c", "other")
        self.write("unreviewed.txt", "x\n")
        self.commit()
        self.git("switch", "-q", "-c", "work", "main")
        self.write("harmless.txt", "x\n")
        self.commit()
        self.assertFalse(judge("main"))
        self.git("merge", "-q", "--no-edit", "other")
        judge("other")
        self.git("switch", "-q", "main")
        self.write("news.txt", "x\n")
        self.commit()
        self.git("switch", "-q", "work")
        self.git("merge", "-q", "--no-edit", "main")
        self.assertFalse(judge("main"), "unreviewed.txt was only judged against another target")

    def test_only_a_merge_of_the_target_is_an_update(self):
        judged, base, head = self.update()
        self.assertFalse(rules.only_updated(self.repo, judged, head, self.base), "it merged something else")
        self.assertFalse(rules.only_updated(self.repo, base, head, judged), "another commit was judged")
        self.assertFalse(rules.only_updated(self.repo, self.base, judged, base), "it's no merge")
        self.assertFalse(rules.only_updated(self.repo, "0" * 40, head, base), "that commit is gone")


if __name__ == "__main__":
    unittest.main()
