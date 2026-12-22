#!/usr/bin/env python3
"""Tests of scripts/ci/app_scenes.py with a stand-in for an app. Standard library only."""

import importlib.util
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("app_scenes", ROOT / "scripts/ci/app_scenes.py")
scenes = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(scenes)

APP = """#!{python}
import json, os, pathlib, sys
seen = dict(args=sys.argv[1:], form=os.environ.get("AZ_FORM"), here=pathlib.Path("apps/x/e2e").is_dir(), tests=json.load(open(os.environ["AZ_E2E"])), backend=os.environ["AZ_BACKEND"], data="AZLIN_DATA" in os.environ)
pathlib.Path({folder!r}, "seen.json").write_text(json.dumps(seen))
print(pathlib.Path({folder!r}, "says").read_text())
sys.exit(int(pathlib.Path({folder!r}, "code").read_text()))
"""


class AppScenes(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.dir = pathlib.Path(self.folder.name).resolve()
        for name in ("apps/x/e2e", "examples", "bins", "out/logs"):
            (self.dir / name).mkdir(parents=True)
        app = self.dir / "bins/AzX"
        app.write_text(APP.format(python=sys.executable, folder=str(self.dir)))
        app.chmod(0o755)
        (self.dir / "apps/x/e2e/x_phone.json").write_text(json.dumps([{"name": "one", "only_on": ["android"], "steps": [{"op": "open", "file": "${REPO}/a"}]}]))

    def tearDown(self):
        self.folder.cleanup()

    def run_it(self, line, says, code=0):
        (self.dir / "says").write_text(says)
        (self.dir / "code").write_text(str(code))
        return scenes.run(scenes.Row(line, 1), "apps/x/e2e/x_phone.json", self.dir / "bins", self.dir / "out", self.dir)

    def test_each_word_of_a_result(self):
        line = "AzX | azlin-x | apps/x/e2e/*.json | | | -"
        self.assertEqual(self.run_it(line, "test result: ok. 2 passed; 0 failed; 0 skipped")[:3], ("ok", 2, 0))
        self.assertEqual(self.run_it(line, "test result: ok. 0 passed; 0 failed; 1 skipped")[:3], ("skipped", 0, 0))
        self.assertEqual(self.run_it(line, "test result: ok. 2 passed; 0 failed; 0 skipped", 139)[0], "RED")
        self.assertEqual(self.run_it(line, "test result: ok. 0 passed; 0 failed; 1 skipped", 139)[0], "RED")
        self.assertEqual(self.run_it(line, "test result: FAILED. 0 passed; 0 failed; 0 xfailed; 1 xpassed; 0 skipped", 1)[0], "RED")
        self.assertEqual(self.run_it(line, "the program says nothing")[0], "RED")
        word, passed, failed, _, why = self.run_it(line, "\x1b[31m  step 3: click → FAILED: no node\ntest result: \x1b[31mFAILED\x1b[0m. 1 passed; 1 failed;", 1)
        self.assertEqual((word, passed, failed, why), ("RED", 1, 1, ["step 3: click → FAILED: no node"]))

    def test_an_app_is_started_as_its_row_says(self):
        self.run_it("AzX | azlin-x | apps/x/e2e/*.json | --data {data}/x --size 1x2 | AZ_FORM=phone AZLIN_DATA= | -", "")
        seen = json.loads((self.dir / "seen.json").read_text())
        self.assertEqual(seen["args"], ["--data", str(self.dir / "out/data/AzX-x_phone/x"), "--size", "1x2"])
        self.assertEqual((seen["form"], seen["backend"], seen["here"], seen["data"]), ("phone", "headless", True, False))
        self.assertEqual(seen["tests"][0]["only_on"], ["android"])

    def test_a_phones_file_gets_the_display_of_a_phone_on_a_desktop(self):
        self.run_it("AzX | azlin-x | apps/x/e2e/*.json | | | pixel8", "")
        test = json.loads((self.dir / "seen.json").read_text())["tests"][0]
        self.assertIn("linux", test["only_on"])
        self.assertEqual([step["op"] for step in test["steps"]], ["resize", "set_display_preset", "open"])
        self.assertEqual(test["steps"][2]["file"], f"{self.dir}/a")

    def test_a_program_without_test_hooks_is_told_apart(self):
        (self.dir / "a").write_bytes(b"x" * 100 + b"AZLIN-BUILD-MARKER:test-hooks")
        (self.dir / "b").write_bytes(b"x" * 100)
        self.assertEqual([scenes.has_test_hooks(self.dir / name) for name in "ab"], [True, False])

    def test_a_star_stays_in_its_folder(self):
        self.assertTrue(scenes.fits("apps/x/e2e/*_phone.json", "apps/x/e2e/a_phone.json"))
        self.assertFalse(scenes.fits("apps/x/e2e/*.json", "apps/x/e2e/host/a.json"))

    def test_every_scenario_file_of_the_repository_has_a_row(self):
        table = scenes.rows(scenes.LIST.read_text(encoding="utf-8"))
        listed = subprocess.run(["git", "ls-files", "apps", "examples"], cwd=ROOT, stdout=subprocess.PIPE, text=True, check=True).stdout.splitlines()
        files = [file for file in listed if file.endswith(".json") and file.split("/")[2].startswith("e2e") and not file.split("/")[2].endswith("_files")]
        self.assertGreater(len(files), 400)
        self.assertEqual([file for file in files if not any(scenes.fits(row.files, file) for row in table)], [])


if __name__ == "__main__":
    os.chdir(ROOT)
    unittest.main()
