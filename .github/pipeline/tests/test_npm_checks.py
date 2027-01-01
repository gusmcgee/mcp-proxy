import json
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
CHECKS = json.loads((ROOT / ".github/pipeline/checks.json").read_text())
STARTED_BY_NPM = ["preinstall", "install", "postinstall", "prepublish", "preprepare", "prepare", "postprepare"]


class NpmChecks(unittest.TestCase):
    def test_a_check_installs_libraries_without_running_what_package_json_names(self):
        checks = [check for check in CHECKS if (ROOT / check.get("in", ".") / "package.json").exists()]
        self.assertTrue(checks)
        for check in checks:
            with self.subTest(check["name"]), tempfile.TemporaryDirectory() as folder:
                package = {"name": "a", "version": "1.0.0"}
                scripts = {name: f"echo {name} >> started" for name in STARTED_BY_NPM}
                Path(folder, "package.json").write_text(json.dumps({**package, "scripts": scripts}))
                Path(folder, "package-lock.json").write_text(
                    json.dumps({**package, "lockfileVersion": 3, "packages": {"": package}})
                )
                before = Path(folder, "node_modules/from-before")
                before.mkdir(parents=True)
                subprocess.run(check["run"], cwd=folder, capture_output=True, check=False)
                self.assertFalse(before.exists(), "npm installed nothing")
                self.assertFalse(Path(folder, "started").exists())


if __name__ == "__main__":
    unittest.main()
