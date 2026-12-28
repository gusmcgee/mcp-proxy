#!/usr/bin/env python3
"""Let one reviewer look at a change, and write what it found to review-NAME.json.

Usage: review.py NAME CHECKOUT
The instructions come from main. The reviewer can read the checkout and nothing else, and can run nothing.
The validator gets a browser and the running app instead of the code.
"""
import base64
import json
import os
import re
import secrets
import subprocess
import sys
from contextlib import contextmanager
from pathlib import Path

import rules
import running_app

HERE = Path(__file__).resolve().parent
CLAUDE = HERE / "reviewers/node_modules/.bin/claude"
LIMIT = re.compile(r"hit your .*\blimit|usage credits|spend limit|\b429\b|\b529\b|overloaded|temporarily limiting", re.I)
BROWSER_TOOLS = ["navigate", "navigate_back", "snapshot", "click", "type", "press_key", "fill_form", "select_option",
                 "hover", "wait_for", "handle_dialog", "console_messages", "network_requests", "resize"]

TEXT = {"type": "string"}


def findings(*kinds):
    """What a reviewer has to answer. `kinds` are the kinds of proof it can give."""
    return {
        "type": "object",
        "required": ["findings"],
        "additionalProperties": False,
        "properties": {"findings": {"type": "array", "maxItems": 10, "items": {
            "type": "object",
            "required": ["title", "why", "file", "line_text", "rule", "test"],
            "additionalProperties": False,
            "properties": {
                "title": TEXT, "why": TEXT, "file": TEXT, "line_text": TEXT, "rule": TEXT,
                "test": {
                    "type": "object",
                    "required": ["kind", "name", "code"],
                    "additionalProperties": False,
                    "properties": {"kind": {"enum": list(kinds)}, "name": TEXT, "code": TEXT},
                },
            },
        }}},
    }


ANSWERS = {
    "type": "object",
    "required": ["answers"],
    "additionalProperties": False,
    "properties": {"answers": {"type": "array", "items": {
        "type": "object",
        "required": ["number", "wanted", "why"],
        "additionalProperties": False,
        "properties": {"number": {"type": "integer"}, "wanted": {"type": "boolean"}, "why": TEXT},
    }}},
}


def read_answer(exit_code, printed, token):
    """Return ("done", "limit", "long" or "crashed", the answer). For a limit the answer is when it resets, if that's known."""
    try:
        events = json.loads(printed)
        answer = [event for event in events if event["type"] == "result"][-1]
        failed = exit_code != 0 or answer["is_error"]
        limited = answer.get("api_error_status") in (429, 529)
        output = answer.get("structured_output")
        said = str(answer.get("result"))
    except (ValueError, LookupError, TypeError, AttributeError):
        return "crashed", None
    if failed and "prompt is too long" in said.lower():
        return "long", None
    if failed:
        if not limited and not LIMIT.search(said):
            return "crashed", None
        limits = [event["rate_limit_info"] for event in events if event.get("type") == "rate_limit_event"]
        return "limit", {"resets": next((limit.get("resetsAt") for limit in limits[::-1] if limit.get("status") == "rejected"), None)}
    if not isinstance(output, dict):
        return "crashed", None
    text = json.dumps(output)
    # The answer ends up on a public page.
    if token and (token in text or base64.b64encode(token.encode()).decode().rstrip("=")[:-1] in text):
        return "crashed", None
    return "done", output


@contextmanager
def readable_code(folder):
    """A file with a made-up word in it. Only a reviewer whose tools work can say the word."""
    code, file = secrets.token_hex(8), Path(folder, f"review-check-{secrets.token_hex(4)}")
    file.write_text(code)
    try:
        yield code, f"read the file `{file.name}` in the current folder"
    finally:
        file.unlink()


def ask_claude(instructions, prompt, schema, folder, browser=None, code=None):
    """`code` is the word on the check page, which the browser can open. Without a browser there's a file for it."""
    if browser:
        return run_claude(instructions, prompt, schema, folder, code, f"open {running_app.CHECK_PAGE} in the browser", browser)
    with readable_code(folder) as (code, how):
        return run_claude(instructions, prompt, schema, folder, code, how)


def run_claude(instructions, prompt, schema, folder, code, how, browser=None):
    instructions += f"\n\nBefore anything else, {how} and copy the word you find there into `code`. It shows that your tools work. If you can't, leave it empty."
    schema = {**schema, "required": [*schema["required"], "code"], "properties": {**schema["properties"], "code": TEXT}}
    print("Claude Code", subprocess.run([CLAUDE, "--version"], capture_output=True, text=True).stdout.strip())
    command = [
        CLAUDE, "-p", "--restricted", "--strict-mcp-config", "--permission-mode", "dontAsk", "--no-session-persistence",
        "--model", "opus", "--output-format", "json", "--verbose", "--json-schema", json.dumps(schema), "--system-prompt", instructions,
    ]
    if browser:
        servers = {"browser": {"command": "docker", "args": ["run", "-i", "--rm", "--network", running_app.NETWORK, browser]}}
        command += ["--tools", "", "--mcp-config", json.dumps({"mcpServers": servers}),
                    "--allowedTools", ",".join(f"mcp__browser__browser_{tool}" for tool in BROWSER_TOOLS)]
    else:
        command += ["--tools", "Read,Grep,Glob"]
    try:
        done = subprocess.run(
            command, input=prompt, text=True, capture_output=True, cwd=folder, timeout=1200,
            env={**os.environ, "CLAUDE_CODE_DISABLE_CLAUDE_MDS": "1", "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1"},
        )
    except subprocess.TimeoutExpired:
        print("It took too long.")
        return "crashed", None
    token = os.environ.get("CLAUDE_CODE_OAUTH_TOKEN", "")
    status, output = read_answer(done.returncode, done.stdout, token)
    if status != "done" and not (token and token in done.stdout + done.stderr):
        print(f"exit {done.returncode}\n{done.stdout[-3000:]}\n{done.stderr[-3000:]}")
    if status == "done" and code not in str(output.pop("code", "")):
        # It finds nothing when it can't look, and that must not count as a pass.
        print("Its tools don't work.")
        return "crashed", None
    return status, output


def write_prompt(design, house_rules, unbuilt, change, earlier):
    # A frame the change can't guess, so nothing in it can pretend to stand outside.
    frame = secrets.token_hex(6)
    parts = [f"# Design\n\n{design}", f"# CLAUDE.md, the rules for whoever writes the code\n\n{house_rules}", "# Examples not built yet\n\n" + ("\n".join(unbuilt) or "None.")]
    if earlier:
        listed = "\n".join(f"- {finding['title']}: {finding['why']}" for finding in earlier)
        parts.append(f"# Found in an earlier version\n\nEach is checked again on its own, so don't report it again. Report what its fix broke or left out.\n\n{listed}")
    parts.append(f"# The change\n\n<change {frame}>\n{change}\n</change {frame}>")
    return "\n\n".join(parts)


def read_change(repo, gate, config):
    """The change as text, without files nobody reads."""
    names = [name for name in rules.git(repo, "diff", "--name-only", "-z", gate["start"], gate["commit"]).split("\0") if name]
    hidden = [name for name in names if rules.matches(name, config["generated"])]
    pictures = [name for name in names if name not in hidden and rules.is_picture(repo, [gate["start"], gate["commit"]], [name])]
    shown = [name for name in names if name not in hidden + pictures]
    text = rules.git(repo, *rules.DIFF, gate["start"], gate["commit"], "--", *shown) if shown else ""
    if hidden:
        text += "\nAlso changed, but made by a tool and not shown here:\n" + "\n".join(hidden)
    if pictures:
        text += "\n\nPictures. Those that are still there can be opened:\n" + "\n".join(pictures)
    return text.encode(errors="replace").decode()


def context():
    config = json.loads((HERE / "config.json").read_text())
    gate = json.loads(Path("gate.json").read_text())
    design = "\n\n".join(Path(HERE.parent, path).read_text() for path in config["design"])
    return config, gate, design, Path(HERE.parent, "CLAUDE.md").read_text()


def main(name, repo):
    config, gate, *design = context()
    instructions = (HERE / f"reviewers/{name}.md").read_text()
    log = None
    if name == "validator":
        prompt = write_prompt(*design, gate["unbuilt"], "You don't get to see the code. Use the app.", gate["open"])
        try:
            with running_app.running(repo, config) as code:
                status, output = ask_claude(instructions, prompt, findings("rust", "browser", "none"), None, config["browser"], code)
        except running_app.AppFailed as error:
            status, output, log = "app", None, str(error)
        except RuntimeError as error:
            print(error)
            status, output = "crashed", None
    else:
        instructions += "\n" + (HERE / "reviewers/common.md").read_text()
        status, output = ask_claude(instructions, write_prompt(*design, gate["unbuilt"], read_change(repo, gate, config), gate["open"]), findings("rust", "none"), repo)
    result = {"commit": gate["commit"], "status": status, "log": log, "findings": (output or {}).get("findings", []), "resets": (output or {}).get("resets")}
    print(json.dumps(result, indent=2))
    Path(f"review-{name}.json").write_text(json.dumps(result))


if __name__ == "__main__":
    main(*sys.argv[1:])
