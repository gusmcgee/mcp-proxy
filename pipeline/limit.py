#!/usr/bin/env python3
"""If the plan's limit is used up, sleep until it resets and its threads had time to go on.

A thread that waits for the limit goes on by itself, so Gus needn't hear about it. It costs one word from Claude.
"""
import os
import subprocess
from time import sleep, time

import decide
import review

TIME_TO_GO_ON = 1800


def main():
    done = subprocess.run(
        [review.CLAUDE, "-p", "--restricted", "--strict-mcp-config", "--no-session-persistence", "--model", "haiku",
         "--tools", "", "--output-format", "json", "--verbose", "Say ok."],
        stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=300,
    )
    status, answer = review.read_answer(done.returncode, done.stdout, os.environ.get("CLAUDE_CODE_OAUTH_TOKEN", ""))
    if status == "limit":
        seconds = decide.pause("waiting", answer["resets"], time()) + TIME_TO_GO_ON
        print(f"The plan's limit is used up. Sleeping for {seconds // 60} minutes.", flush=True)
        sleep(seconds)


if __name__ == "__main__":
    main()
