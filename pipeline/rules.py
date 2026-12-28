"""Judge a change by what it touches, and pick its reviewers.

Nothing here runs or trusts the change's own code. It is only read, as text.
"""
import json
import re
import subprocess
from dataclasses import dataclass, field
from fnmatch import fnmatch

import weakened
from run_tests import WRITTEN, read_list


@dataclass
class File:
    path: str
    old_path: str | None = None
    status: str = "M"  # A added, D deleted, M changed, R moved
    added: list[str] = field(default_factory=list)
    removed: list[str] = field(default_factory=list)
    before: str = ""  # the whole file, where it's code
    after: str = ""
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
    tests: set[str]  # the name of every test there is with the change
    messages: str = ""  # of the branch's commits, which close issues too


def matches(path, patterns):
    """Patterns read as in .gitignore: "/a/b" from the top, "tests/" a folder anywhere, "*.sql" a name anywhere."""
    *folders, name = path.split("/")
    return any(
        (path + "/").startswith(pattern[1:] if pattern.endswith("/") else pattern[1:] + "/") if pattern.startswith("/")
        else pattern[:-1] in folders if pattern.endswith("/")
        else path == pattern if "/" in pattern
        else fnmatch(name, pattern)
        for pattern in patterns
    )


# --- The rules. Each yields ("blocked", "ask" or "tests", reason). "tests" goes to the second reviewer, not to Gus.

NUMBER = r"(?:https://github\.com/[\w.-]+/[\w.-]+/issues/|(?:[\w.-]+/[\w.-]+)?#)(\d+)"
MENTION = re.compile(rf"\b(part of|close[sd]?|fix(?:e[sd])?|resolve[sd]?)\s*:?\s+{NUMBER}", re.I)
EXAMPLE = re.compile(r"`(\w+::[\w:]+)`")


def mentions(text):
    """Return the issues a text names, as {number: whether merging closes it}."""
    named = {}
    for word, number in MENTION.findall(text or ""):
        named[int(number)] = named.get(int(number), False) or word.lower() != "part of"
    return named


def size(change, config):
    skip = config["tests"] + config["generated"]
    lines = sum(len(f.added) + len(f.removed) for f in change.files if not matches(f.path, skip))
    if lines > config["max_lines"]:
        yield "blocked", f"It has {lines} changed lines without tests, pictures and generated files. The limit is {config['max_lines']}, so split it."


def issue(change, config):
    named = mentions(change.body)
    if not named:
        yield "blocked", "The description names no issue. Add `Part of #n`, or `Closes #n` if it finishes the issue."
    elif not any(change.issues.get(number) is not None for number in named):
        yield "blocked", f"{', '.join(f'#{number}' for number in named)} isn't an open issue."


def closing(change, config):
    """An issue may only be closed by what finishes it. Its commits close it too."""
    named = mentions(change.body)
    for number, closes in mentions(change.messages).items():
        named[number] = named.get(number, False) or closes
    for number, closes in named.items():
        found = EXAMPLE.findall(change.issues.get(number) or "")
        unbuilt = [name for name in found if name in change.new_list]
        files = [path.rsplit("/", 1)[-1].removesuffix(".rs") for path in config["examples"]]
        unknown = [name for name in found if name.split("::")[0] in files and name.split("::")[-1] not in change.tests]
        built_now = [name for name in found if name in change.old_list and name not in change.new_list]
        if closes and unbuilt:
            yield "blocked", f"It would close #{number}, but {', '.join(unbuilt)} isn't built yet. Write `Part of #{number}`, also in its commits."
        if closes and unknown:
            yield "blocked", f"It would close #{number}, but {', '.join(unknown)} doesn't exist. Correct the name in the issue, or have the example written first."
        if not closes and built_now and not unbuilt:
            yield "blocked", f"It builds the last example of #{number}, so write `Closes #{number}`."


def coverage(change, config):
    """Code that no check runs would ship without a test."""
    named = {word.removeprefix("./").rstrip("/") for check in change.new_checks or [] for word in [*check["run"], check.get("in", "")]}
    needs_none = config["protected"] + config["generated"]
    left = sorted({
        f.path for f in change.files
        if f.status != "D" and (weakened.language(f.path) or matches(f.path, config["screens"] + config["manifests"]))
        and not matches(f.path, needs_none) and "." not in named and not any(f.path.startswith(f"{word}/") for word in named if word)
    })
    if left:
        yield "blocked", f"No check covers {', '.join(map(quote, left[:5]))}, so nothing would test it. Add a check that runs its folder's tests to `{config['checks']}` in this pull request."


def examples(change, config):
    touched = [f for f in change.files if any(matches(path, config["examples"]) for path in f.paths)]
    not_app = config["tests"] + config["protected"] + config["generated"] + config["docs"] + config["manifests"] + [config["not_built_yet"]]
    app = [f for f in change.files if not matches(f.path, not_app)]
    if touched and app:
        yield "blocked", "It changes the approved examples and app code together. Put the examples in their own pull request."
    elif touched:
        yield "ask", "It changes the approved examples."

    before = "\n".join(f.before for f in touched)
    after = "\n".join(f.after for f in touched)
    for name in change.new_list:
        function = re.compile(rf"\bfn {re.escape(name.split('::')[-1])}\b")
        if name not in change.old_list and (function.search(before) or not function.search(after)):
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
        yield "ask", f"It changes files that decide how changes are judged: {', '.join(map(quote, paths[:5]))}{more}."
    for f in change.files:
        if f.link:
            yield "blocked", f"{quote(f.path)} is a link. Links can point reviewers at files outside the change."


def tests(change, config):
    compared = []
    for f in change.files:
        was_test, is_test = (bool(path) and matches(path, config["tests"]) for path in (f.old_path or f.path, f.path))
        was_code, is_code = (bool(weakened.language(path)) for path in (f.old_path or f.path, f.path))
        if was_test and was_code and (f.status == "D" or not is_code):
            yield "tests", f"It deletes the test file {quote(f.old_path or f.path)}."
        elif was_test and not was_code and f.status != "A":
            yield "tests", f"It changes {quote(f.path)}, which tests compare against."
        elif is_code or was_code:
            compared.append((f.path if is_code else f.old_path, was_test or is_test, f.before, f.after))
        if any(ALLOWED.search(line) for line in f.added) and not is_test:
            yield "ask", f"It switches off code warnings for all of {quote(f.path)}."
    for reason in weakened.compare(compared):
        yield "tests", shorten(reason)


ALLOWED = re.compile(r"^\s*#!\[allow\(")
SQL_COMMENT = re.compile(r"--[^\n]*|/\*[\s\S]*?\*/")
DELETES_DATA = re.compile(
    r"\bdrop\s+(?:table|column|schema|database)\b|\btruncate\b|\bdelete\s+from\b|\bset\s+\w+\s*=\s*null\b"
    r"|\balter\s+table\b[^;]*\bdrop\s+(?!constraint|index|default|not|identity|expression)\w", re.I,
)
DELETES_DATA_IN_CODE = re.compile(r"\b(?:drop|truncate)\s+(?:table|column|schema|database)\b|\bdrop_(?:table|column)\b", re.I)


def stored_data(change, config):
    for f in change.files:
        if matches(f.path, config["tests"]) or matches(f.path, config["docs"]):
            continue
        added = SQL_COMMENT.sub("", "\n".join(f.added))
        if matches(f.path, config["migrations"]):
            if f.status != "A":
                yield "ask", f"It changes or deletes the existing migration {quote(f.old_path or f.path)}."
            if found := DELETES_DATA.search(added):
                yield "ask", f"It deletes stored data in {quote(f.path)}: {quote(found[0])}"
        elif found := DELETES_DATA_IN_CODE.search(added):
            yield "ask", f"It deletes stored data in {quote(f.path)}: {quote(found[0])}"


def quote(text):
    """Text from the change, on one line, so it can't notify anyone or start a line of its own."""
    return "`" + " ".join(text.split()).replace("`", "'").encode(errors="replace").decode() + "`"


def shorten(reason):
    head, colon, detail = reason.partition(": ")
    if not colon:
        return reason
    return f"{head}: {quote(detail if len(detail) <= 120 else detail[:117] + '...')}"


def pick_reviewers(change, config):
    quiet = config["docs"] + config["generated"] + config["tests"] + [config["not_built_yet"]]
    picked = ["code"]
    if any(matches(path, config["risky_paths"]) or not matches(path, quiet) for f in change.files for path in f.paths):
        picked.append("security")
    shown = set(change.old_list) - set(change.new_list) or any(matches(f.path, config["screens"]) and f.status != "D" for f in change.files)
    if config["app"] and shown:  # Without an app to open it could only guess.
        picked.append("validator")
    return picked


def judge(change, config):
    verdict = {"blocked": [], "ask": [], "tests": [], "reviewers": pick_reviewers(change, config)}

    def apply(rule):
        for kind, reason in rule(change, config):
            if reason not in verdict[kind]:
                verdict[kind].append(reason)

    for rule in (protected, coverage, examples, tests, stored_data, closing):
        apply(rule)
    # Without app code it needs no issue and has no size limit if Gus is asked about it anyway. Neither does a step's
    # plan, because its issues are filed from it.
    no_code = config["protected"] + config["generated"] + config["examples"] + [config["not_built_yet"]] + config["docs"]
    free = config["plans"] + (no_code if verdict["ask"] else [])
    if not all(matches(path, free) for f in change.files for path in f.paths):
        apply(size)
        apply(issue)
    return verdict


# --- Reading a change out of git.

def git(repo, *args):
    done = subprocess.run(["git", "--literal-pathspecs", "-C", repo, *args], capture_output=True)
    if done.returncode:
        raise RuntimeError(f"git {args[0]} failed: {done.stderr.decode(errors='replace')}")
    # Names that aren't UTF-8 have to survive the trip back into git.
    return done.stdout.decode(errors="surrogateescape")


# The change must not be able to hide its lines, for example by calling a file binary in .gitattributes.
DIFF = ["diff", "--text", "--no-ext-diff", "--no-textconv", "-M"]
HUNK = re.compile(r"^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@")


PICTURE = b"\x89PNG\r\n\x1a\n".decode(errors="surrogateescape")


def is_picture(repo, commits, paths):
    """Whether it's a picture by its name and by how it starts, in every version. The name alone could hide text."""
    return all(path.endswith(".png") for path in paths) and all(
        git(repo, "show", f"{commit}:{path}").startswith(PICTURE)
        for commit in commits for path in paths if git(repo, "ls-tree", commit, "--", path)
    )


def merge_base(repo, base, head):
    return git(repo, "merge-base", base, head).strip()


def load(repo, base, head, config, body, issues):
    start = merge_base(repo, base, head)

    def read(commit, path):
        """The file's text, or nothing if the commit doesn't have it."""
        return git(repo, "show", f"{commit}:{path}") if git(repo, "ls-tree", commit, "--", path) else ""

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
        if f.link or not is_picture(repo, [start, head], f.paths):
            f.added, f.removed = changed_lines(git(repo, *DIFF, "-U0", start, head, "--", *f.paths))
        if any(weakened.language(path) for path in f.paths) and not f.link:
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
        checks(start), checks(head), test_names(repo, head, config),
        git(repo, "log", "--format=%B", f"{start}..{head}"),
    )


def test_names(repo, commit, config):
    """The name of every test in the project's Rust test folders, and of the pipeline's own without `test_`."""
    def listed(*folders):
        found = git(repo, "ls-tree", "-r", "-z", "--name-only", commit, "--", *folders)
        return [git(repo, "show", f"{commit}:{path}") for path in found.split("\0") if path]

    rust = [name for text in listed(*(project["tests"] for project in config["projects"])) for name in WRITTEN.findall(text)]
    scripts = [name for text in listed(config["script_tests"]) for name in re.findall(r"^\s*def test_(\w+)", text, re.M)]
    return {*rust, *scripts}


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
    start = merge_base(repo, base, head)
    diff = subprocess.run(["git", "-C", repo, *DIFF, start, head], capture_output=True, check=True).stdout
    done = subprocess.run(["git", "patch-id", "--verbatim"], input=diff, capture_output=True, check=True)
    return done.stdout.decode().split(" ")[0]


def only_updated(repo, judged, head, base):
    """Whether `head` is the judged commit with its target merged in, and nobody edited anything on the way.

    Lines that moved closer together change the patch id, so that alone would call it a new version.
    """
    parents = git(repo, "rev-list", "--parents", "-n", "1", head).split()[1:]
    if len(parents) != 2 or parents[0] != judged:
        return False
    if subprocess.run(["git", "-C", repo, "merge-base", "--is-ancestor", parents[1], base]).returncode:
        return False
    merged = subprocess.run(["git", "-C", repo, "merge-tree", "--write-tree", *parents], capture_output=True, text=True)
    return merged.returncode == 0 and merged.stdout.strip() == git(repo, "rev-parse", f"{head}^{{tree}}").strip()
