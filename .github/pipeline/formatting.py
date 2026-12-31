#!/usr/bin/env -S uv run --script
import argparse
import os
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUFF = ["uvx", "--quiet", "ruff@0.17.8"]
PRETTIER = ["npx", "--yes", "--quiet", "prettier@3.10.3"]


@dataclass
class Tool:
    name: str
    command: list[str]
    endings: tuple[str, ...]
    fix: list[list[str]]
    check: list[list[str]]


TOOLS = [
    Tool(
        "Ruff",
        RUFF,
        (".py",),
        fix=[
            ["check", "--fix", "--output-format=concise", "--force-exclude"],
            ["format", "--quiet", "--force-exclude"],
        ],
        check=[["check", "--output-format=concise", "--force-exclude"], ["format", "--check", "--force-exclude"]],
    ),
    Tool(
        "Prettier",
        PRETTIER,
        (".js", ".jsx", ".mjs", ".cjs", ".ts", ".tsx", ".mts", ".cts"),
        fix=[["--write", "--log-level=warn"]],
        check=[["--check"]],
    ),
]


@dataclass
class Staged:
    path: str
    mode: str
    blob: str


def git(*arguments, text=None):
    return subprocess.run(["git", *arguments], cwd=ROOT, input=text, stdout=subprocess.PIPE, check=True).stdout


def names(output):
    return [os.fsdecode(name) for name in output.split(b"\0") if name]


def run(tool, steps, folder, files, quiet=False):
    mine = [f"./{path}" for path in files if path.endswith(tool.endings)]
    if not mine:
        return True
    commands = [[*tool.command, *step, *mine] for step in steps]
    done = [subprocess.run(command, cwd=folder, capture_output=quiet, check=False) for command in commands]
    return not any(command.returncode for command in done)


def works(tool):
    try:
        return subprocess.run([*tool.command, "--version"], cwd=ROOT, capture_output=True, check=False).returncode == 0
    except OSError:
        return False


def everything(check):
    files = [
        path
        for path in names(git("ls-files", "-z", "--cached", "--others", "--exclude-standard"))
        if is_file(ROOT / path)
    ]
    passed = [run(tool, tool.check if check else tool.fix, ROOT, files) for tool in TOOLS]
    if check and not all(passed):
        print("To fix what can be fixed by itself: uv run .github/pipeline/formatting.py")
    return all(passed)


def is_file(path):
    return path.is_file() and not path.is_symlink()


def write_staged_files_to(folder):
    git("checkout-index", "--all", "--force", f"--prefix={folder}/")


def staged_files():
    paths = names(git("diff", "--cached", "--name-only", "--diff-filter=d", "-z"))
    listed = names(git("--literal-pathspecs", "ls-files", "--stage", "-z", "--", *paths)) if paths else []
    entries = [Staged(path, *info.split()[:2]) for info, path in (entry.split("\t", 1) for entry in listed)]
    return [entry for entry in entries if entry.mode.startswith("100")]


def staged():
    files = [file for file in staged_files() if any(file.path.endswith(tool.endings) for tool in TOOLS)]
    tools = []
    for tool in TOOLS:
        if any(file.path.endswith(tool.endings) for file in files):
            if works(tool):
                tools.append(tool)
            else:
                print(
                    f"{tool.name} doesn't run here, so nothing was formatted with it. GitHub will check.",
                    file=sys.stderr,
                )
    paths = [file.path for file in files]
    with tempfile.TemporaryDirectory() as folder:
        write_staged_files_to(folder)
        failed = [tool for tool in tools if not run(tool, tool.fix, folder, paths, quiet=True)]
        if failed:
            write_staged_files_to(folder)
            for tool in failed:
                run(tool, tool.check[:1], folder, paths)
            print("Not committed. Fix the lines above, stage them and commit again.", file=sys.stderr)
            return False
        fixed = {path: Path(folder, path).read_bytes() for path in paths}
    changed = {}
    for file in files:
        before = git("cat-file", "blob", file.blob)
        if fixed[file.path] != before:
            changed[file.path] = file
            here = ROOT / file.path
            if is_file(here) and here.read_bytes() == before:
                here.write_bytes(fixed[file.path])
    # `git commit FILE` locks the real index before this hook runs, so it would keep the unformatted file.
    only_named_files = Path(os.environ.get("GIT_INDEX_FILE", "")).name.startswith("next-index-")
    if changed and only_named_files:
        print(f"Not committed, but formatted now: {', '.join(changed)}. Commit again.", file=sys.stderr)
        return False
    for file in changed.values():
        blob = git("hash-object", "-w", "--stdin", text=fixed[file.path]).decode().strip()
        git("update-index", "--cacheinfo", f"{file.mode},{blob},{file.path}")
    return True


def main():
    parser = argparse.ArgumentParser(description="Format and lint the Python and TypeScript.")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="change nothing, fail if something would change")
    mode.add_argument("--staged", action="store_true", help="only what is about to be committed")
    options = parser.parse_args()
    return 0 if (staged() if options.staged else everything(options.check)) else 1


if __name__ == "__main__":
    sys.exit(main())
