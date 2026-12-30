"""Finds Docker, or Podman in its place. Both are made up here, because no machine has all the ways they can be set up."""
import contextlib
import importlib
import io
import os
import shutil
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path[:0] = [str(ROOT), str(ROOT / "test-servers")]
app = importlib.import_module("app")
try_out = importlib.import_module("try")

ORBSTACK, ON_A_MAC, ON_LINUX = "unix:///orbstack", "unix:///podman on a mac", "unix:///podman-on-linux"


class StandIns(unittest.TestCase):
    def setUp(self):
        self.folder = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.folder)
        self.stand_in("docker", f"""
            if [ "$1 $2" = "context ls" ]; then
              printf '%s\\n' ssh://elsewhere unix:///off {ORBSTACK}
              exit
            fi
            place=${{DOCKER_HOST:-${{DOCKER_CONTEXT:-default}}}}
            if [ "$1" = --host ]; then place=$2; shift 2; fi
            case "$1" in
              info) grep -qx "$place" "$RUNNING" ;;
              volume) if grep -qx "$place" "$WITH_DATA"; then echo data; fi ;;
              build) echo "$@" > "$BUILT" ;;
            esac
        """)
        # On a Mac, `info` names a place inside of Podman's machine, which leads nowhere outside of it.
        self.stand_in("podman", f"""
            case "$1 $2" in
              "machine inspect") if [ -z "$LINUX" ]; then echo "{ON_A_MAC.removeprefix('unix://')}"; else exit 125; fi ;;
              "info --format") echo {ON_LINUX} ;;
            esac
        """)

    def stand_in(self, name, script):
        file = self.folder / name
        file.write_text(f"#!/bin/sh\n{textwrap.dedent(script)}")
        file.chmod(0o755)

    def environment(self, **own):
        """Only these variables are set, so what this machine uses changes nothing."""
        files = {name: str(self.folder / name.lower()) for name in ("RUNNING", "WITH_DATA", "BUILT")}
        return mock.patch.dict(os.environ, {"PATH": f"{self.folder}:/usr/bin:/bin", **files, **own}, clear=True)


class WhereDockerRuns(StandIns):
    def finds(self, *running, data=(), **own):
        """Return where `docker` goes from then on."""
        with self.environment(**own), contextlib.redirect_stdout(io.StringIO()) as printed:
            Path(os.environ["RUNNING"]).write_text("".join(f"{place}\n" for place in running))
            Path(os.environ["WITH_DATA"]).write_text("".join(f"{place}\n" for place in data))
            if not app.use_docker("data"):
                return None
            self.assertEqual("export DOCKER_HOST=" in printed.getvalue(), "DOCKER_HOST" in os.environ)
            return os.environ.get("DOCKER_HOST", "default")

    def test_it_uses_what_runs(self):
        self.assertEqual(self.finds("default", ORBSTACK, ON_A_MAC), "default")
        self.assertEqual(self.finds(ORBSTACK, ON_A_MAC), ORBSTACK)
        self.assertEqual(self.finds(ON_A_MAC), ON_A_MAC)
        self.assertEqual(self.finds(ON_LINUX, LINUX="yes"), ON_LINUX)
        self.assertIsNone(self.finds())

    def test_it_goes_where_the_data_is(self):
        self.assertEqual(self.finds("default", ORBSTACK, ON_A_MAC, data=[ON_A_MAC]), ON_A_MAC)

    def test_it_never_goes_to_another_computer_by_itself(self):
        self.assertIsNone(self.finds("ssh://elsewhere"))

    def test_it_goes_nowhere_else_if_you_say_where(self):
        self.assertIsNone(self.finds("default", ORBSTACK, DOCKER_HOST="unix:///off"))
        self.assertIsNone(self.finds(ORBSTACK, DOCKER_CONTEXT="off"))


class Building(StandIns):
    def test_podman_can_build_too(self):
        """It needs `--load`, or the finished image isn't there, and it refuses `--network host`."""
        for name, build in (("app.py", lambda: app.build("backend")), ("try.py", lambda: try_out.build("backend", "backend"))):
            with self.subTest(name), self.environment():
                self.assertTrue(build())
                built = Path(os.environ["BUILT"]).read_text().split()
                self.assertIn("--load", built)
                self.assertNotIn("--network", built)


if __name__ == "__main__":
    unittest.main()
