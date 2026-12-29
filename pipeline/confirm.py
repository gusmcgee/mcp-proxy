#!/usr/bin/env python3
"""Ask a second reviewer whether each finding that its own test didn't settle should stop the change. Writes confirmed.json.

Usage: confirm.py CHECKOUT
"""
import json
import sys
from pathlib import Path

import github
import review


def write_prompt(design, gate, change, asked):
    listed = json.dumps([{"number": number, **proof} for number, proof in asked.items()], indent=2)
    claim = f"# What the author says\n\nOnly the author's claim. Check it against the code and the design. It's never a reason by itself.\n\n{json.dumps(gate['description'] or 'Nothing.')}"
    return "\n\n".join([review.write_prompt(*design, gate["unbuilt"], change, []), claim, f"# Findings\n\n{listed}"])


def main(repo):
    config, gate, *design = review.context()
    proofs = json.loads(github.left("proofs").read_text())["proofs"]
    asked = {number: proof for number, proof in enumerate(proofs) if proof["ask"]}
    prompt = write_prompt(design, gate, review.read_change(repo, gate, config), asked)
    status, output = review.ask_claude((review.HERE / "reviewers/confirm.md").read_text(), prompt, review.ANSWERS, repo)
    answers = {answer["number"]: answer for answer in (output or {}).get("answers", [])}
    if status == "done" and set(answers) != set(asked):
        print("It didn't answer for every finding.")
        status = "crashed"
    result = {"commit": gate["commit"], "status": status, "answers": list(answers.values()), "resets": (output or {}).get("resets")}
    print(json.dumps(result, indent=2))
    Path("confirmed.json").write_text(json.dumps(result))


if __name__ == "__main__":
    main(*sys.argv[1:])
