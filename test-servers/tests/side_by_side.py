import os
import subprocess
import sys
import time
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from queue import SimpleQueue

COPIES_AT_ONCE = 4


def names(suite):
    for test in suite:
        if isinstance(test, unittest.TestSuite):
            yield from names(test)
        else:
            yield test.id()


def builds_every_image(name):
    return name.startswith("test_try.")


def main():
    folder = Path(__file__).parent
    free_copies = SimpleQueue()
    for number in range(COPIES_AT_ONCE):
        free_copies.put(number)

    def passes(name):
        number = free_copies.get()
        start = time.monotonic()
        done = subprocess.run(
            [sys.executable, "-m", "unittest", name],
            cwd=folder,
            env={**os.environ, "COPY": str(number)},
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            check=False,
        )
        free_copies.put(number)
        passed = done.returncode == 0
        print(f"{'pass' if passed else 'FAIL'}  {name}  {time.monotonic() - start:.0f}s", flush=True)
        if not passed:
            print(done.stdout, flush=True)
        return passed

    in_order = sorted(names(unittest.defaultTestLoader.discover(str(folder))), key=builds_every_image, reverse=True)
    with ThreadPoolExecutor(COPIES_AT_ONCE) as pool:
        results = list(pool.map(passes, in_order))
    if not results:
        return "no tests ran"
    if failed := results.count(False):
        return f"{failed} of {len(results)} tests failed"
    print(f"{len(results)} tests passed")


if __name__ == "__main__":
    sys.exit(main())
