import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).parents[1] / "planted_bugs.py"

CODE = """\
pub fn double(number: u32) -> u32 {
    // Twice as much.
    number * 2
}
"""
NOTES = "// Nothing yet.\n"
TESTS = """\
#[test]
fn doubles() {
    assert_eq!(small::double(4), 8);
}

#[test]
fn reads_the_other_folder() {
    assert_eq!(std::fs::read_to_string("../test-servers/answer").unwrap(), "42");
}
"""


def patch(line, instead, must_fail="doubles", before=CODE, path="backend/src/lib.rs"):
    lines = before.splitlines()
    at = lines.index(line)
    changed = [f" {text}" for text in lines]
    changed[at : at + 1] = [f"-{line}", f"+{instead}"]
    count = len(lines)
    header = [
        f"Must fail: {must_fail}",
        f"diff --git a/{path} b/{path}",
        f"--- a/{path}",
        f"+++ b/{path}",
        f"@@ -1,{count} +1,{count} @@",
    ]
    return "\n".join([*header, *changed]) + "\n"


BUG = patch("    number * 2", "    number * 3")
NO_BUG = patch("// Nothing yet.", "// Still nothing.", before=NOTES, path="backend/src/notes.rs")


class PlantedInASmallRealProject(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        # Below the top folder of a repository, `git apply` skips files without a word.
        subprocess.run(["git", "init", "--quiet"], cwd=self.root, check=True)
        self.write(
            "backend/Cargo.toml",
            '[package]\nname = "small"\nversion = "0.0.0"\nedition = "2024"\nautotests = false\n[[test]]\nname = "all"\n',
        )
        self.write("backend/src/lib.rs", CODE)
        self.write("backend/src/notes.rs", NOTES)
        self.write("backend/tests/all.rs", "mod small;\n")
        self.write("backend/tests/small.rs", TESTS)
        self.write("test-servers/answer", "42")
        subprocess.run(
            ["cargo", "generate-lockfile", "--offline"], cwd=self.root / "backend", check=True, capture_output=True
        )

    def write(self, path, text):
        file = self.root / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(text)

    def run_with(self, **patches):
        for name, text in patches.items():
            self.write(f"backend/planted-bugs/{name}.patch", text)
        done = subprocess.run([sys.executable, SCRIPT, self.root], capture_output=True, text=True, check=False)
        return done.returncode, done.stdout + done.stderr

    def test_a_noticed_bug_is_fine_and_never_touches_the_real_code(self):
        code, output = self.run_with(tripled=BUG)
        self.assertEqual(code, 0, output)
        self.assertIn("tripled: noticed", output)
        self.assertEqual((self.root / "backend/src/lib.rs").read_text(), CODE)

    def test_a_bug_that_nothing_notices_is_red_even_after_one_in_another_file_that_was_noticed(self):
        code, output = self.run_with(first=BUG, second=NO_BUG)
        self.assertEqual(code, 1, output)
        self.assertIn("first: noticed", output)
        self.assertIn("second: nothing noticed this bug", output)

    def test_a_patch_that_no_longer_fits_is_red(self):
        code, output = self.run_with(old=patch("    number + 2", "    number + 3", before=CODE.replace("*", "+")))
        self.assertEqual(code, 1, output)
        self.assertIn("old: the patch doesn't apply", output)

    def test_a_patch_that_does_not_compile_is_red(self):
        code, output = self.run_with(broken=patch("    number * 2", "    nonsense"))
        self.assertEqual(code, 1, output)
        self.assertIn("broken: the code doesn't compile", output)

    def test_a_test_that_fails_without_the_bug_proves_nothing(self):
        needs_the_other_folder = patch("    number * 2", "    number * 3", must_fail="reads_the_other_folder")
        _, output = self.run_with(tripled=needs_the_other_folder)
        self.assertNotIn("doesn't pass without a planted bug", output)
        self.write("test-servers/answer", "41")
        code, output = self.run_with(tripled=needs_the_other_folder)
        self.assertEqual(code, 1, output)
        self.assertIn("reads_the_other_folder doesn't pass without a planted bug", output)

    def test_a_patch_has_to_name_a_test_that_exists(self):
        for text, problem in [
            (
                patch("    number * 2", "    number * 3", must_fail="triples"),
                "triples doesn't pass without a planted bug",
            ),
            (BUG.partition("\n")[2], "the first line has to be"),
        ]:
            with self.subTest(problem):
                code, output = self.run_with(tripled=text)
                self.assertEqual(code, 1, output)
                self.assertIn(problem, output)

    def test_a_bug_is_planted_whatever_its_file_is_called(self):
        self.write("backend/planted-bugs/unnoticed.diff", NO_BUG)
        code, output = self.run_with(tripled=BUG)
        self.assertEqual(code, 1, output)
        self.assertIn("unnoticed: nothing noticed this bug", output)

    def test_no_patches_at_all_is_red(self):
        code, output = self.run_with()
        self.assertEqual(code, 1, output)
        self.assertIn("no planted bugs", output)


if __name__ == "__main__":
    unittest.main()
