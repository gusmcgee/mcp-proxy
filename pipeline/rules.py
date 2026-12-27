"""Judge a change by what it touches, and pick its reviewers.

Nothing here runs or trusts the change's own code. It is only read, as text.
"""
import json
import re
import subprocess
from collections import Counter
from dataclasses import dataclass, field
from fnmatch import fnmatch

from run_tests import read_list


@dataclass
class File:
    path: str
    old_path: str | None = None
    status: str = "M"  # A added, D deleted, M changed, R moved
    added: list[str] = field(default_factory=list)
    removed: list[str] = field(default_factory=list)
    before: str | None = None  # the whole file, where it was read
    after: str | None = None
    link: bool = False

    @property
    def paths(self):
        return [path for path in (self.path, self.old_path) if path]


@dataclass
class Change:
    files: list[File]
    body: str | None
    issues: dict[int, str | None]  # each issue the body names, or None if it isn't an open issue
    old_list: list[str]
    new_list: list[str]
    old_checks: list | None
    new_checks: list | None


def matches(path, patterns):
    """"dir/" matches what's inside it, "*.sql" and "Cargo.toml" match a name anywhere, "a/b" one path."""
    name = path.rsplit("/", 1)[-1]
    return any(
        path.startswith(pattern) if pattern.endswith("/")
        else path == pattern if "/" in pattern
        else fnmatch(name, pattern)
        for pattern in patterns
    )


# --- The rules. Each yields ("blocked" or "ask", reason).

MENTION = re.compile(r"\b(part of|close[sd]?|fix(?:e[sd])?|resolve[sd]?)\s*:?\s+#(\d+)", re.I)
EXAMPLE = re.compile(r"`(\w+::[\w:]+)`")


def mentions(body):
    """Return the issues a description names, as {number: whether merging closes it}."""
    named = {}
    for word, number in MENTION.findall(body or ""):
        named[int(number)] = named.get(int(number), False) or word.lower() != "part of"
    return named


def size(change, config):
    skip = config["tests"] + config["generated"]
    lines = sum(len(f.added) + len(f.removed) for f in change.files if not matches(f.path, skip))
    if lines > config["max_lines"]:
        yield "blocked", f"It has {lines} changed lines without tests and generated files. The limit is {config['max_lines']}, so split it."


def issue(change, config):
    named = mentions(change.body)
    if not named:
        yield "blocked", "The description names no issue. Add `Part of #n`, or `Closes #n` if it builds the issue's last example."
    for number, closes in named.items():
        text = change.issues.get(number)
        if text is None:
            yield "blocked", f"#{number} isn't an open issue."
            continue
        examples = EXAMPLE.findall(text)
        unbuilt = [name for name in examples if name in change.new_list]
        built_now = [name for name in examples if name in change.old_list and name not in change.new_list]
        if closes and unbuilt:
            yield "blocked", f"It would close #{number}, but {', '.join(unbuilt)} isn't built yet. Write `Part of #{number}`."
        if not closes and built_now and not unbuilt:
            yield "blocked", f"It builds the last example of #{number}, so write `Closes #{number}`."


def examples(change, config):
    touched = [f for f in change.files if any(matches(path, config["examples"]) for path in f.paths)]
    not_app = config["tests"] + config["protected"] + config["generated"] + config["docs"] + [config["not_built_yet"]]
    app = [f for f in change.files if not matches(f.path, not_app)]
    if touched and app:
        yield "blocked", "It changes the approved examples and app code together. Put the examples in their own pull request."
    elif touched:
        yield "ask", "It changes the approved examples."

    written = "\n".join(line for f in touched for line in f.added)
    for name in change.new_list:
        if name not in change.old_list and not re.search(rf"\bfn {re.escape(name.split('::')[-1])}\b", written):
            yield "blocked", f"{name} can't go back on the not-built-yet list. Fix the code instead."


def protected(change, config):
    kept = all(check in (change.new_checks or []) for check in change.old_checks or [])
    if not kept or change.new_checks is None:
        yield "ask", "It removes or changes an existing check."
    paths = sorted({
        path for f in change.files for path in f.paths
        if matches(path, config["protected"]) and path != config["checks"]
    })
    if paths:
        more = f" and {len(paths) - 5} more" if len(paths) > 5 else ""
        yield "ask", f"It changes files that decide how changes are judged: {', '.join(paths[:5])}{more}."
    for f in change.files:
        if f.link:
            yield "blocked", f"{f.path} is a link. Links can point reviewers at files outside the change."


SOURCE = ["*.rs", "*.py", "*.js", "*.jsx", "*.ts", "*.tsx"]
A_TEST = re.compile(r"#\[(?:\w+::)*test\b|^\s*(?:async )?def test_|\b(?:it|test)(?:\.\w+)?\(\s*['\"`]", re.M)
ASSERTION = re.compile(r"(?<![.\w])(?:self\.)?(?:assert\w*!?|expect)\s*\(")
ASSERTION_IN_APP = re.compile(r"\bassert\w*!\s*\(")
SWITCHED_OFF = re.compile(
    r"#\[ignore|cfg_attr\(.*\bignore\b|\b(?:it|test|describe)\.(?:skip|only|fixme|fails|todo|skipIf|runIf)\b"
    r"|\bx(?:it|describe)\(|unittest\.(?:skip|expectedFailure)|pytest\.mark\.(?:skip|xfail)"
)
LOOSENED = re.compile(r"#!?\[cfg\(|\bretr(?:y|ies)\b\s*[:=(]|\btimeout\w*\s*[:=(]|\bpassWithNoTests\b", re.I)


CALLED_ON = re.compile(r"\s*(?:\.\s*\w+)+\s*\(")


def statements(text, start):
    """Every call in `text` that begins with `start`, with what's called on its result, without the layout."""
    found = Counter()
    for match in start.finditer(text):
        kept, depth, quoted, at = [match[0]], 1, False, match.end()
        while at < len(text) and depth:
            char = text[at]
            if char == "\\":
                char = text[at:at + 2]
            elif char == '"':
                quoted = not quoted
            elif not quoted:
                depth += {"(": 1, ")": -1}.get(char, 0)
            at += len(char)
            if quoted or not char.isspace():
                kept.append(char)
            if not depth and (more := CALLED_ON.match(text, at)):
                kept.append(re.sub(r"\s", "", more[0]))
                depth, at = 1, more.end()
        found["".join(kept).replace(",)", ")")] += 1
    return found


def weakened_tests(change, config):
    lost_assertions, lost_tests = Counter(), 0
    for f in change.files:
        in_tests = any(matches(path, config["tests"]) for path in f.paths)
        if not matches(f.path, SOURCE):
            continue
        if in_tests and f.status == "D":
            yield "ask", f"It deletes the test file {f.path}."
            continue
        for line in f.added:
            if SWITCHED_OFF.search(line) or in_tests and LOOSENED.search(line):
                yield "ask", f"It switches off or loosens a test in {f.path}: `{shorten(line)}`"
        before = f.before if f.before is not None else "\n".join(f.removed)
        after = f.after if f.after is not None else "\n".join(f.added)
        start = ASSERTION if in_tests else ASSERTION_IN_APP
        lost_assertions.update(statements(before, start))
        lost_assertions.subtract(statements(after, start))
        lost_tests += len(A_TEST.findall(before)) - len(A_TEST.findall(after))
    if lost_tests > 0:
        yield "ask", f"It removes a test ({lost_tests} fewer than before)."
    for statement in +lost_assertions:
        yield "ask", f"It removes or changes what a test checks: `{shorten(statement)}`"


DELETES_DATA = re.compile(r"\bdrop\s+(?:table|column|schema|database)\b|\bdelete\s+from\b|\btruncate\b", re.I)


def stored_data(change, config):
    for f in change.files:
        for line in f.added:
            if matches(f.path, ["*.sql"]) and DELETES_DATA.search(line):
                yield "ask", f"It deletes stored data in {f.path}: `{shorten(line)}`"


def shorten(text):
    text = text.strip().replace("`", "'")
    return text if len(text) <= 120 else text[:117] + "..."


def pick_reviewers(change, config):
    risky = re.compile(config["risky_words"], re.I)
    quiet = config["docs"] + config["generated"] + config["tests"]
    picked = ["code"]
    if any(
        any(matches(path, config["risky_paths"]) for path in f.paths)
        or not matches(f.path, quiet) and any(risky.search(line) for line in f.added + f.removed)
        for f in change.files
    ):
        picked.append("security")
    if set(change.old_list) - set(change.new_list) or any(matches(f.path, config["screens"]) for f in change.files):
        picked.append("validator")
    return picked


def judge(change, config):
    rules = [protected, examples, weakened_tests, stored_data]
    # When Gus has to look at all of it anyway, it needs no issue and has no size limit.
    if not all(matches(f.path, config["protected"] + config["generated"]) for f in change.files):
        rules += [size, issue]
    verdict = {"blocked": [], "ask": [], "reviewers": pick_reviewers(change, config)}
    for rule in rules:
        for kind, reason in rule(change, config):
            if reason not in verdict[kind]:
                verdict[kind].append(reason)
    return verdict


# --- Reading a change out of git.

def git(repo, *args, check=True):
    done = subprocess.run(["git", "-C", repo, *args], capture_output=True, check=check)
    return done.stdout.decode(errors="replace")


# The change must not be able to hide its lines, for example by calling a file binary in .gitattributes.
DIFF = ["diff", "--text", "--no-ext-diff", "--no-textconv", "-M"]
HUNK = re.compile(r"^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@")


def load(repo, base, head, config, body, issues):
    start = git(repo, "merge-base", base, head).strip()

    def read(commit, path):
        return git(repo, "show", f"{commit}:{path}", check=False)

    files = []
    fields = iter(git(repo, "diff", "--raw", "-z", "-M", "--no-abbrev", start, head).split("\0"))
    for info in fields:
        if not info:
            break
        _, new_mode, _, _, status = info[1:].split(" ")
        first = next(fields)
        moved = status[0] in "RC"
        f = File(next(fields) if moved else first, first if moved else None, status[0])
        f.link = new_mode in ("120000", "160000")
        f.added, f.removed = changed_lines(git(repo, *DIFF, "-U0", start, head, "--", *f.paths))
        if matches(f.path, SOURCE):
            f.before = read(start, f.old_path or f.path)
            f.after = read(head, f.path)
        files.append(f)

    def checks(commit):
        try:
            found = json.loads(read(commit, config["checks"]))
            return found if isinstance(found, list) else None
        except ValueError:
            return None

    return Change(
        files, body, issues,
        read_list(read(start, config["not_built_yet"])), read_list(read(head, config["not_built_yet"])),
        checks(start), checks(head),
    )


def changed_lines(diff):
    added, removed = [], []
    left_old = left_new = 0
    for line in diff.split("\n"):
        if left_old and line.startswith("-"):
            removed.append(line[1:])
            left_old -= 1
        elif left_new and line.startswith("+"):
            added.append(line[1:])
            left_new -= 1
        elif match := HUNK.match(line):
            left_old, left_new = (int(count or 1) for count in match.groups())
    return added, removed


def patch_id(repo, base, head):
    """The same for two versions of a branch when its own change is the same, down to the spaces."""
    start = git(repo, "merge-base", base, head).strip()
    diff = subprocess.run(["git", "-C", repo, *DIFF, start, head], capture_output=True, check=True).stdout
    done = subprocess.run(["git", "patch-id", "--verbatim"], input=diff, capture_output=True, check=True)
    return done.stdout.decode().split(" ")[0]
