import json
import re
import subprocess
from dataclasses import dataclass, field
from fnmatch import fnmatch
from pathlib import PurePosixPath

from run_tests import WRITTEN, read_list

CODE = ["*.rs", "*.py", "*.js", "*.jsx", "*.mjs", "*.cjs", "*.ts", "*.tsx", "*.mts", "*.cts"]
ADDED, DELETED, MODIFIED, MOVED = "A", "D", "M", "R"


@dataclass
class File:
    path: str
    old_path: str | None = None
    status: str = MODIFIED
    added: list[str] = field(default_factory=list)
    removed: list[str] = field(default_factory=list)
    before: str = ""
    after: str = ""
    link: bool = False

    @property
    def paths(self):
        return [path for path in (self.path, self.old_path) if path]


@dataclass
class Change:
    files: list[File]
    body: str | None
    issues: dict[int, str | None]
    old_list: list[str]
    new_list: list[str]
    old_checks: list | None
    new_checks: list | None
    test_names: set[str]
    commit_messages: str = ""


def matches(path, patterns):
    *folders, name = path.split("/")
    path_and_folders = (PurePosixPath(path), *PurePosixPath(path).parents)
    return any(
        any(part.full_match(pattern.strip("/")) for part in path_and_folders)
        if pattern.startswith("/")
        else pattern[:-1] in folders
        if pattern.endswith("/")
        else path == pattern
        if "/" in pattern
        else fnmatch(name, pattern)
        for pattern in patterns
    )


NUMBER = r"(?:https://github\.com/[\w.-]+/[\w.-]+/issues/|(?:[\w.-]+/[\w.-]+)?#)(\d+)"
MENTION = re.compile(rf"\b(part of|close[sd]?|fix(?:e[sd])?|resolve[sd]?)\s*:?\s+{NUMBER}", re.IGNORECASE)
EXAMPLE = re.compile(r"`(\w+::[\w:]+)`")


def mentions(text):
    named = {}
    for word, number in MENTION.findall(text or ""):
        named[int(number)] = named.get(int(number), False) or word.lower() != "part of"
    return named


def size(change, config):
    skip = config["tests"] + config["generated"]
    lines = sum(len(f.added) + len(f.removed) for f in change.files if not matches(f.path, skip))
    if lines > config["max_lines"]:
        yield (
            "blocked",
            f"It has {lines} changed lines without tests, pictures and generated files. The limit is {config['max_lines']}, so split it.",
        )


def issue(change, config):
    named = mentions(change.body)
    if not named:
        yield "blocked", "The description names no issue. Add `Part of #n`, or `Closes #n` if it finishes the issue."
    elif not any(change.issues.get(number) is not None for number in named):
        yield "blocked", f"{', '.join(f'#{number}' for number in named)} isn't an open issue."


def closing(change, config):
    named = mentions(change.body)
    for number, closes in mentions(change.commit_messages).items():
        named[number] = named.get(number, False) or closes
    for number, closes in named.items():
        found = EXAMPLE.findall(change.issues.get(number) or "")
        unbuilt = [name for name in found if name in change.new_list]
        files = [path.rsplit("/", 1)[-1].removesuffix(".rs") for path in config["examples"]]
        unknown = [
            name for name in found if name.split("::")[0] in files and name.split("::")[-1] not in change.test_names
        ]
        built_now = [name for name in found if name in change.old_list and name not in change.new_list]
        if closes and unbuilt:
            yield (
                "blocked",
                f"It would close #{number}, but {', '.join(unbuilt)} isn't built yet. Write `Part of #{number}`, also in its commits.",
            )
        if closes and unknown:
            yield (
                "blocked",
                f"It would close #{number}, but {', '.join(unknown)} doesn't exist. Correct the name in the issue, or have the example written first.",
            )
        if not closes and built_now and not unbuilt:
            yield "blocked", f"It builds the last example of #{number}, so write `Closes #{number}`."


def coverage(change, config):
    named = {
        word.removeprefix("./").rstrip("/")
        for check in change.new_checks or []
        for word in [*check["run"], check.get("in", "")]
    }
    needs_none = config["protected"] + config["generated"]
    left = sorted(
        {
            f.path
            for f in change.files
            if f.status != DELETED
            and matches(f.path, CODE + config["screens"] + config["manifests"])
            and not matches(f.path, needs_none)
            and "." not in named
            and not any(f.path.startswith(f"{word}/") for word in named if word)
        }
    )
    if left:
        yield (
            "blocked",
            f"No check covers {', '.join(map(quote, left[:5]))}, so nothing would test it. Add a check that runs its folder's tests to `{config['checks']}`, with the job it belongs to, in this pull request.",
        )


def examples(change, config):
    touched = [f for f in change.files if any(matches(path, config["examples"]) for path in f.paths)]
    not_app = (
        config["tests"]
        + config["protected"]
        + config["generated"]
        + config["docs"]
        + config["manifests"]
        + [config["not_built_yet"]]
    )
    app = [f for f in change.files if not matches(f.path, not_app)]
    if touched and app:
        yield (
            "blocked",
            "It changes the approved examples and app code together. Put the examples in their own pull request.",
        )
    elif touched:
        yield "ask", "It changes the approved examples."

    before = "\n".join(f.before for f in touched)
    after = "\n".join(f.after for f in touched)
    for name in change.new_list:
        function = re.compile(rf"\bfn {re.escape(name.split('::')[-1])}\b")
        if name not in change.old_list and (function.search(before) or not function.search(after)):
            yield (
                "blocked",
                f"{name} can't go back on the not-built-yet list. Fix the code instead. If the example itself is meant to change, give its test a new name, here and in the design.",
            )


def protected(change, config):
    kept = all(check in (change.new_checks or []) for check in change.old_checks or [])
    if not kept or change.new_checks is None:
        yield "ask", "It removes or changes an existing check."
    paths = sorted({path for f in change.files for path in f.paths if matches(path, config["protected"])})
    if paths:
        more = f" and {len(paths) - 5} more" if len(paths) > 5 else ""
        yield "ask", f"It changes files that decide how changes are judged: {', '.join(map(quote, paths[:5]))}{more}."
    for f in change.files:
        if f.link:
            yield "blocked", f"{quote(f.path)} is a link. Links can point reviewers at files outside the change."


def tests(change, config):
    for f in change.files:
        old_path = f.old_path or f.path
        if matches(old_path, config["tests"]):
            if not matches(old_path, CODE):
                if f.status != ADDED:
                    yield "tests", f"It changes {quote(f.path)}, which tests compare against."
            elif f.status == DELETED or not matches(f.path, CODE):
                yield "tests", f"It deletes the test file {quote(old_path)}."
        if any(ALLOWED.search(line) for line in f.added) and not matches(f.path, config["tests"]):
            yield "ask", f"It switches off code warnings for all of {quote(f.path)}."


ALLOWED = re.compile(r"^\s*#!\[allow\(")
SQL_COMMENT = re.compile(r"--[^\n]*|/\*[\s\S]*?\*/")
DELETES_DATA = re.compile(
    r"\bdrop\s+(?:table|column|schema|database)\b|\btruncate\b|\bdelete\s+from\b|\bset\s+[\"\w]+\s*=\s*null\b"
    r"|\balter\s+table\b[^;]*\bdrop\s+(?!(?:constraint|index|default|not|identity|expression)\b)[\"\w]",
    re.IGNORECASE,
)
DELETES_DATA_IN_CODE = re.compile(
    r"\b(?:drop|truncate)\s+(?:table|column|schema|database)\b|\bdrop_(?:table|column)\b", re.IGNORECASE
)


def stored_data(change, config):
    for f in change.files:
        if matches(f.path, config["tests"]) or matches(f.path, config["docs"]):
            continue
        added = SQL_COMMENT.sub("", "\n".join(f.added))
        if matches(f.path, config["migrations"]):
            if f.status != ADDED:
                yield (
                    "ask",
                    f"It changes or deletes the existing migration {quote(f.old_path or f.path)}. An app that already ran it refuses to start if its text changed.",
                )
            if found := DELETES_DATA.search(added):
                yield "ask", f"It deletes stored data in {quote(f.path)}: {quote(found[0])}"
        elif found := DELETES_DATA_IN_CODE.search(added):
            yield "ask", f"It deletes stored data in {quote(f.path)}: {quote(found[0])}"


def quote(text):
    return "`" + " ".join(text.split()).replace("`", "'").encode(errors="replace").decode() + "`"


def pick_reviewers(change, config):
    shown = set(change.old_list) - set(change.new_list) or any(
        matches(f.path, config["screens"])
        and not matches(f.path, config["tests"] + config["protected"])
        and f.status != DELETED
        for f in change.files
    )
    return ["code", "app"] if config["app"] and shown else ["code"]


def judge(change, config):
    verdict = {"blocked": [], "ask": [], "tests": [], "reviewers": pick_reviewers(change, config)}

    def apply(rule):
        for kind, reason in rule(change, config):
            if reason not in verdict[kind]:
                verdict[kind].append(reason)

    for rule in (protected, coverage, examples, tests, stored_data, closing):
        apply(rule)
    without_app_code = (
        config["protected"] + config["generated"] + config["examples"] + [config["not_built_yet"]] + config["docs"]
    )
    without_issue_or_limit = config["plans"] + (without_app_code if verdict["ask"] else [])
    paths = [path for f in change.files for path in f.paths]
    if not all(matches(path, without_issue_or_limit) for path in paths):
        apply(size)
    if not all(matches(path, without_issue_or_limit + config["docs"]) for path in paths):
        apply(issue)
    return verdict


def git(repo, *args):
    done = subprocess.run(["git", "--literal-pathspecs", "-C", repo, *args], capture_output=True, check=False)
    if done.returncode:
        raise RuntimeError(f"git {args[0]} failed: {done.stderr.decode(errors='replace')}")
    return done.stdout.decode(errors="surrogateescape")


DIFF_THAT_HIDES_NOTHING = ["diff", "--text", "--no-ext-diff", "--no-textconv", "-M"]
HUNK = re.compile(r"^@@ -\d+(?:,(\d+))? \+\d+(?:,(\d+))? @@")


REGULAR_FILE = "100"
HOW_A_PNG_STARTS = b"\x89PNG\r\n\x1a\n".decode(errors="surrogateescape")


def is_picture(repo, commits, paths):
    return all(path.endswith(".png") for path in paths) and all(
        found.startswith(REGULAR_FILE) and git(repo, "show", f"{commit}:{path}").startswith(HOW_A_PNG_STARTS)
        for commit in commits
        for path in paths
        if (found := git(repo, "ls-tree", commit, "--", path))
    )


def merge_base(repo, base, head):
    return git(repo, "merge-base", base, head).strip()


def read(repo, commit, path):
    return git(repo, "show", f"{commit}:{path}") if git(repo, "ls-tree", commit, "--", path) else ""


def load(repo, base, head, config, body, issues):
    start = merge_base(repo, base, head)
    files = []
    fields = iter(git(repo, "diff", "--raw", "-z", "-M", "--no-abbrev", start, head).split("\0"))
    for info in fields:
        if not info:
            break
        _, new_mode, _, _, status = info[1:].split(" ")
        first = next(fields)
        moved = status[0] == MOVED
        f = File(next(fields) if moved else first, first if moved else None, status[0])
        f.link = new_mode in ("120000", "160000")
        if not is_picture(repo, [start, head], f.paths):
            f.added, f.removed = changed_lines(git(repo, *DIFF_THAT_HIDES_NOTHING, "-U0", start, head, "--", *f.paths))
        if any(matches(path, config["examples"]) for path in f.paths) and not f.link:
            f.before = read(repo, start, f.old_path or f.path)
            f.after = read(repo, head, f.path)
        files.append(f)

    def checks(commit):
        try:
            found = json.loads(read(repo, commit, config["checks"]))
            return found if isinstance(found, list) else None
        except ValueError:
            return None

    return Change(
        files,
        body,
        issues,
        read_list(read(repo, start, config["not_built_yet"])),
        read_list(read(repo, head, config["not_built_yet"])),
        checks(start),
        checks(head),
        test_names(repo, head, config),
        git(repo, "log", "--format=%B", f"{start}..{head}"),
    )


def test_names(repo, commit, config):
    def listed(*folders):
        found = git(repo, "ls-tree", "-r", "-z", "--name-only", commit, "--", *folders)
        return [git(repo, "show", f"{commit}:{path}") for path in found.split("\0") if path]

    rust = [
        name for text in listed(*(project["tests"] for project in config["projects"])) for name in WRITTEN.findall(text)
    ]
    scripts = [
        name
        for text in listed(config["script_tests"])
        for name in re.findall(r"^\s*def test_(\w+)", text, re.MULTILINE)
    ]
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
