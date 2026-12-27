"""Find tests that a change removed, switched off or loosened.

It compares the code before and after as tokens, so comments, layout and brackets inside strings don't matter.
It can't see everything: a test can also be weakened through a helper. Running the old tests on the new code covers that.
"""
import re
from collections import Counter

QUOTED = r'"(?:\\.|[^"\\])*"'
LANGUAGES = {
    "rust": rf"""
        (?P<skip>//[^\n]*|/\*[\s\S]*?\*/|\s+)
        |[bc]?r(?P<fence>\#*)"[\s\S]*?"(?P=fence) |[bc]?{QUOTED}
        |b?'(?:\\(?:x..|u\{{[^}}]*\}}|.)|[^\\'])' |'\w+ |\w+ |.""",
    "script": rf"""
        (?P<skip>//[^\n]*|/\*[\s\S]*?\*/|\s+)
        |{QUOTED} |'(?:\\.|[^'\\\n])*' |`(?:\\.|[^`\\])*`
        |(?<=[(,=:\[!&|?;\s])/(?![/*\s])(?:\\.|\[(?:\\.|[^\]\n])*\]|[^/\\\n\[])+/\w* |[\w$]+ |.""",
    "python": rf"""
        (?P<skip>\#[^\n]*|\\\n|[^\S\n]+)
        |\"\"\"[\s\S]*?\"\"\" |'''[\s\S]*?''' |{QUOTED} |'(?:\\.|[^'\\\n])*' |\w+ |\n |.""",
}
LANGUAGES = {name: re.compile(pattern, re.X | re.S) for name, pattern in LANGUAGES.items()}
ENDINGS = {"rs": "rust", "py": "python", **dict.fromkeys(["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts"], "script")}

OPEN, CLOSE = set("([{"), set(")]}")
ASSERTS = {
    "rust": re.compile(r"\w*assert\w*|panic|unreachable"),
    "script": re.compile(r"assert\w*|expect"),
    "python": re.compile(r"assert\w*|raises"),
}
WAITS = re.compile(r"(?i)\w*(?:retr(?:y|ies)|timeout|sleep)\w*")


def language(path):
    return ENDINGS.get(path.rsplit(".", 1)[-1])


def tokenize(text, kind):
    return [match[0] for match in LANGUAGES[kind].finditer(text) if match["skip"] is None]


def block(tokens, start):
    """Return the position after the bracket that closes the one at `start`."""
    depth = 0
    for at in range(start, len(tokens)):
        depth += (tokens[at] in OPEN) - (tokens[at] in CLOSE)
        if not depth:
            return at + 1
    return len(tokens)


def assertions(tokens, kind):
    """Every assertion, written without layout, counted."""
    found = Counter()
    for at, token in enumerate(tokens):
        if not ASSERTS[kind].fullmatch(token):
            continue
        end = at + 1
        following = tokens[end:end + 1]
        if kind == "rust":
            if following != ["!"]:
                continue
            end = block(tokens, end + 1)
        elif token == "assert" and kind == "python":
            while end < len(tokens) and tokens[end] != "\n":
                end = block(tokens, end) if tokens[end] in OPEN else end + 1
        elif following and following[0] in "(.":
            # expect(x).not.toBe(3), assert.equal(a, b)
            while end < len(tokens) and tokens[end] in ("(", "."):
                end = block(tokens, end) if tokens[end] == "(" else end + 2
        else:
            continue
        found[joined(tokens[at:end])] += 1
    return found


def joined(tokens):
    kept = [token for token in tokens if token != "\n"]
    return "".join(
        token for at, token in enumerate(kept)
        if not (token == "," and kept[at + 1:at + 2] and kept[at + 1] in CLOSE)
    )


def rust_tests(tokens):
    """Return {name: (attributes, body)} for every test, and the tokens that belong to tests."""
    tests, inside, attributes, at = {}, [], [], 0
    while at < len(tokens):
        if tokens[at] == "#" and tokens[at + 1:at + 2] == ["["]:
            end = block(tokens, at + 1)
            attributes.append(joined(tokens[at + 2:end - 1]))
            at = end
        elif attributes and tokens[at] in ("fn", "mod") and "{" in tokens[at:]:
            start = tokens.index("{", at)
            end = block(tokens, start)
            if tokens[at] == "fn" and any(re.fullmatch(r"(?:\w+::)*test(?:\(.*\))?", each) for each in attributes):
                tests[tokens[at + 1]] = (sorted(attributes), tokens[start:end])
                inside += tokens[at:end]
            elif tokens[at] == "mod" and "cfg(test)" in attributes:
                more, _ = rust_tests(tokens[start + 1:end - 1])
                tests.update(more)
                inside += tokens[at:end]
            attributes, at = [], end
        elif attributes and tokens[at] in ("pub", "async", "unsafe", "(", ")", "crate", "super"):
            at += 1
        else:
            attributes, at = [], at + 1
    return tests, inside


OFF_IN_SCRIPTS = re.compile(r"\b(?:it|test|describe)\.(?:skip|only|fixme|fails|todo|skipIf|runIf)\b|\bx(?:it|describe)\(")
OFF_IN_PYTHON = re.compile(r"\bunittest\.(?:skip\w*|expectedFailure)|\bskipTest\(|\bpytest\.(?:mark\.)?(?:skip\w*|xfail)")
A_TEST = {"script": re.compile(r"(?<![.\w])(?:it|test)(?:\.\w+)*\("), "python": re.compile(r"\bdef test_")}


def waits(body):
    return Counter(joined(body[at:at + 6]) for at, token in enumerate(body) if WAITS.fullmatch(token))


def compare(files):
    """`files` holds (path, whether all of it is test code, text before, text after). Return the reasons to ask."""
    reasons, lost, fewer = [], Counter(), 0
    for path, in_tests, before, after in files:
        kind = language(path)
        old, new = tokenize(before, kind), tokenize(after, kind)
        if kind == "rust":
            old_tests, old_inside = rust_tests(old)
            new_tests, new_inside = rust_tests(new)
            fewer += len(old_tests) - len(new_tests)
            for name, (attributes, body) in new_tests.items():
                if name not in old_tests:
                    if any("ignore" in each for each in attributes):
                        reasons.append(f"It switches a test off in {path}: {name}")
                    continue
                old_attributes, old_body = old_tests[name]
                if attributes != old_attributes:
                    reasons.append(f"It changes how the test {name} runs: {', '.join(attributes)}")
                if body.count("return") > old_body.count("return"):
                    reasons.append(f"The test {name} can now stop early.")
                if waits(body) - waits(old_body):
                    reasons.append(f"The test {name} now retries or waits longer.")
            if (joined(new).count("#![cfg") > joined(old).count("#![cfg")) and new_tests:
                reasons.append(f"It switches a test off in {path}, or all of them.")
            if not in_tests:
                old, new = old_inside, new_inside
        else:
            # Words stay apart here, because "def test_x" and "deftest_x" differ.
            old_text, new_text = " ".join(old), " ".join(new)
            old_text, new_text = (re.sub(r" ?([.(]) ?", r"\1", text) for text in (old_text, new_text))
            fewer += len(A_TEST[kind].findall(old_text)) - len(A_TEST[kind].findall(new_text))
            off = OFF_IN_SCRIPTS if kind == "script" else OFF_IN_PYTHON
            if in_tests and Counter(off.findall(new_text)) - Counter(off.findall(old_text)):
                reasons.append(f"It switches a test off in {path}.")
            if not in_tests:
                continue
        lost.update(assertions(old, kind))
        lost.subtract(assertions(new, kind))
    if fewer > 0:
        reasons.append(f"It removes a test ({fewer} fewer than before).")
    reasons += [f"It changes what a test checks: {statement}" for statement in +lost]
    return reasons
