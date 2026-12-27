#!/usr/bin/env python3
"""Ask a second reviewer whether each proven finding should stop the change. Writes confirmed.json.

Usage: confirm.py CHECKOUT
"""
import json
import sys
from pathlib import Path

import review


def main(repo):
    config, gate, design = review.context(repo)
    proofs = json.loads(Path("proofs.json").read_text())["proofs"]
    asked = {number: proof for number, proof in enumerate(proofs) if proof["proven"] and proof["finding"]["reviewer"] != "earlier"}
    listed = json.dumps([{"number": number, **proof} for number, proof in asked.items()], indent=2)
    prompt = review.write_prompt(design, gate["unbuilt"], review.read_change(repo, gate, config), []) + f"\n\n# Findings\n\n{listed}"
    status, output = review.ask_claude((review.HERE / "reviewers/confirm.md").read_text(), prompt, review.ANSWERS, repo)
    answers = {answer["number"]: answer for answer in (output or {}).get("answers", [])}
    if status == "done" and set(answers) != set(asked):
        print("It didn't answer for every finding.")
        status = "crashed"
    result = {"commit": gate["commit"], "status": status, "answers": list(answers.values())}
    print(json.dumps(result, indent=2))
    Path("confirmed.json").write_text(json.dumps(result))


if __name__ == "__main__":
    main(*sys.argv[1:])
