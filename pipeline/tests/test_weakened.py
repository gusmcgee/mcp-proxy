import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parents[1]))
import weakened

RUST = "placeholder/tests/random.rs"


def reasons(before, after, path=RUST, in_tests=True):
    return weakened.compare([(path, in_tests, before, after)])


def rust(body, attributes="#[test]", name="x"):
    return f"{attributes}\nfn {name}() {{\n    {body}\n}}\n"


class Case(unittest.TestCase):
    def assert_asks(self, found, text):
        self.assertIn(text, " / ".join(found))

    def assert_fine(self, before, after, **more):
        self.assertEqual(reasons(before, after, **more), [])


class Assertions(Case):
    def test_adding_a_test_is_fine(self):
        old = rust("assert_eq!(n(), 3);")
        self.assert_fine(old, old + rust("assert!(true);", name="y"))

    def test_loosening_one_asks(self):
        found = reasons(rust("assert_eq!(n, 3);"), rust("assert!(n > 0);"))
        self.assert_asks(found, "assert_eq!(n,3)")

    def test_moving_one_is_fine(self):
        old = rust("assert_eq!(n, 3);")
        found = weakened.compare([(RUST, True, old, ""), ("placeholder/tests/other.rs", True, "", old)])
        self.assertEqual(found, [])

    def test_a_changed_expected_value_is_seen_whatever_stands_before_it(self):
        for argument in ["say(\")\")", "x.find(')')", "x.find('\"')", 'p(r#"{"a": ":)"}"#)', "// 1) count\n        n", "vec![1, 2]",
                         "/* ) */ n", r"x('\\')", r'p(r"C:\")', "f::<'a>(b\")\")"]:
            with self.subTest(argument):
                old, new = (rust(f"assert_eq!(\n        {argument},\n        {value}\n    );") for value in (3, 4))
                self.assert_asks(reasons(old, new), "assert_eq!(")
                more = old + rust("assert!(true);", name="y")
                self.assert_fine(old, more)

    def test_spaces_inside_a_string_matter_and_outside_do_not(self):
        old = rust('assert_eq!(n, "a b");')
        self.assert_asks(reasons(old, rust('assert_eq!(n, "a  b");')), '"a b"')
        self.assert_fine(old, rust('assert_eq!(\n        n, // why\n        "a b",\n    );'))

    def test_every_kind_of_rust_assertion_counts(self):
        for kind in ["prop_assert_eq!(n, 3)", "assert_eq![n, 3]", "assert_matches!(n, 3)", 'panic!("3")', "debug_assert!(n == 3)"]:
            with self.subTest(kind):
                self.assert_asks(reasons(rust(f"{kind};"), rust("n();")), "3")

    def test_commenting_a_test_out_asks(self):
        old = rust("assert_eq!(n, 3);")
        new = "\n".join("// " + line for line in old.splitlines())
        self.assert_asks(reasons(old, new), "removes a test")
        self.assert_asks(reasons(old, f"/*\n{old}*/"), "removes a test")

    def test_scripts_and_python(self):
        for path, old, new in [
            ("web/a.test.ts", "expect(n).toBe(3);", "expect(n).toBeTruthy();"),
            ("web/a.test.ts", "expect(f(')')).toBe(3)", "expect(f(')')).toBe(4)"),
            ("web/a.test.ts", "assert.equal(n, 3)", "assert.equal(n, 4)"),
            ("web/a.test.ts", "expect(`)`).toBe(3)", "expect(`)`).toBe(4)"),
            ("a/test_a.py", "self.assertEqual(f(')'), 3)", "self.assertEqual(f(')'), 4)"),
            ("a/test_a.py", "assert n() == 3\nx()", "assert n() == 4\nx()"),
            ("a/test_a.py", "assert n(\n  1) == 3\nx()", "x()"),
        ]:
            with self.subTest(old):
                self.assert_asks(reasons(old, new, path=path), "changes what a test checks")
                self.assert_fine(old, old + "\nmore()", path=path)

    def test_removing_a_python_or_script_test_that_asserts_nothing_asks(self):
        for path, old in [("a/test_a.py", "def test_x(self):\n    go()\n"), ("web/a.test.ts", "it('works', () => go());")]:
            with self.subTest(path):
                self.assert_asks(reasons(old, "", path=path), "removes a test")

    def test_expect_on_a_rust_result_is_not_an_assertion(self):
        self.assert_fine(rust('go().expect("works"); assert!(a);'), rust("go(); assert!(a);"))


class AppFiles(Case):
    def test_an_assertion_the_app_itself_makes_is_not_a_test(self):
        self.assert_fine('fn main() { assert!(!key.is_empty(), "set it"); }', "fn main() {}", in_tests=False)

    def test_tests_inside_an_app_file_count(self):
        old = "fn a() {}\n#[cfg(test)]\nmod tests {\n" + rust("assert_eq!(add(1), 2);") + "}\n"
        self.assert_asks(reasons(old, old.replace("2", "3"), in_tests=False), "add(1),2")
        self.assert_asks(reasons(old, "fn a() {}", in_tests=False), "removes a test")
        self.assert_fine(old, "fn b() { assert!(true); }\n" + old, in_tests=False)


class SwitchedOff(Case):
    def test_changing_how_an_existing_test_runs_asks(self):
        for attributes in ["#[test]\n#[ignore]", '#[test]\n#[ignore = "slow"]', "#[test]\n#[should_panic]", "#[cfg(unix)]\n#[test]",
                           "#[test]\n#[cfg_attr(ci, ignore)]"]:
            with self.subTest(attributes):
                old = rust("assert!(a);")
                self.assert_asks(reasons(old, rust("assert!(a);", attributes)), "how the test x runs")

    def test_a_new_test_that_expects_a_panic_is_fine(self):
        self.assert_fine("", rust("go();", "#[test]\n#[should_panic]"))

    def test_a_new_test_that_is_switched_off_asks(self):
        for path, new in [(RUST, rust("go();", "#[test]\n#[ignore]")), ("a.test.ts", "it.skip('x', () => {})"),
                          ("a.test.ts", "it.only('x', () => {})"), ("a.test.ts", "xit('x', () => {})"), ("test_a.py", "@unittest.skip('x')"),
                          ("test_a.py", "self.skipTest('x')"), ("test_a.py", "pytest.skip('x')")]:
            with self.subTest(new):
                self.assert_asks(reasons("", new, path=path), "switches a test off")

    def test_the_same_words_elsewhere_are_fine(self):
        self.assert_fine("", "fn go() { it.skip(1); } // #[ignore]", in_tests=False)
        self.assert_fine("", rust('say("#[ignore]");'))

    def test_a_whole_file_may_not_be_switched_off(self):
        old = rust("assert!(a);")
        self.assert_asks(reasons(old, "#![cfg(windows)]\n" + old), "switches a test off")

    def test_retries_and_longer_waits_in_an_existing_test_ask(self):
        self.assert_asks(reasons(rust("go();"), rust("let retries = 3; go();")), "retries or waits longer")
        self.assert_asks(reasons(rust("timeout(5, go());"), rust("timeout(50, go());")), "retries or waits longer")

    def test_a_new_test_about_timeouts_is_fine(self):
        old = rust("go();")
        self.assert_fine(old, old + rust("timeout(5, go()); let retries = 1; assert!(a);", name="y"))

    def test_leaving_an_existing_test_early_asks(self):
        found = reasons(rust("assert!(a);"), rust("if b() { return; } assert!(a);"))
        self.assert_asks(found, "can now stop early")


if __name__ == "__main__":
    unittest.main()
