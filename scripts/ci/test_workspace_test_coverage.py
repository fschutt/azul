#!/usr/bin/env python3
"""scripts/workspace_test_coverage.sh on a small repository: an app that people do not get from us may have tests that no command runs, and
nothing else may (python3 -I scripts/ci/test_workspace_test_coverage.py). `cargo` is a stand-in that prints the members."""
import json
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent.parent / "workspace_test_coverage.sh"
OFFERED = 'schema = 1\ndesktop = ["AzNotes"]\n# "AzNotes" was here once\nkept_back = [\n    "AzClock", # and not "AzNotes"\n    "AzMaps",\n]\ninternal = ["AzSelfTest"]\n'
# name of the package -> its folder
MEMBERS = {"azlin-clock": "apps/clock", "azlin-notes": "apps/notes", "azlin-selftest": "apps/selftest", "azlin-pim": "libs/pim", "clock": "libs/clock"}
APPS = {"apps/clock": "AzClock", "apps/notes": "AzNotes", "apps/selftest": "AzSelfTest"}
TESTED = {name: "tested" for name in MEMBERS}


class MemberCoverage(unittest.TestCase):
    def run_script(self, kinds, commands=None, extra="", offered=OFFERED):
        """The script on the small repository: `kinds` says the kind of each member, `commands` the members that a command names."""
        with tempfile.TemporaryDirectory() as folder:
            top = Path(folder).resolve()
            for name, path in MEMBERS.items():
                (top / path / "src").mkdir(parents=True)
                (top / path / "Cargo.toml").write_text(f'[package]\nname = "{name}"\n')
                (top / path / "src/lib.rs").write_text("#[test]\nfn works() {}\n")
            for path, package in APPS.items():
                (top / path / "app.toml").write_text(f'schema = 1\n\n[app]\nslug = "x"\npackage = "{package}"   # a comment\n')
            (top / "apps/offered.toml").write_text(offered)
            (top / "scripts/ci").mkdir(parents=True)
            shutil.copy(SCRIPT, top / "scripts")
            (top / "scripts/workspace_test_members.txt").write_text("".join(f"{kind}: {name}   # why\n" for name, kind in kinds.items()) + extra)
            names = [*(MEMBERS if commands is None else commands), *(f"other-{n}" for n in range(100))]
            (top / "scripts/ci/own_ci.py").write_text(f"class Unit:\n    packages = {names!r}\n\n\ndef units():\n    return [Unit]\n")
            (top / "bin").mkdir()
            packages = [{"name": name, "manifest_path": str(top / path / "Cargo.toml")} for name, path in MEMBERS.items()]
            (top / "members.json").write_text(json.dumps({"packages": packages}))
            (top / "bin/cargo").write_text(f"#!/bin/sh\ncat '{top}/members.json'\n")
            (top / "bin/cargo").chmod(0o755)
            env = {**os.environ, "PATH": f"{top}/bin{os.pathsep}{os.environ['PATH']}"}
            done = subprocess.run(["bash", str(top / "scripts/workspace_test_coverage.sh")], env=env, capture_output=True, text=True, timeout=60)
            return done.returncode, done.stdout + done.stderr

    def red(self, words, *args, **more):
        code, said = self.run_script(*args, **more)
        self.assertEqual(code, 1, said)
        self.assertIn(words, said)

    def test_an_app_that_is_kept_back_needs_no_command(self):
        others = [name for name in MEMBERS if name != "azlin-clock"]
        code, said = self.run_script({**TESTED, "azlin-clock": "kept-back"}, others)
        self.assertEqual(code, 0, said)
        # the same app as `tested:` without a command is red: the line above is what makes the difference
        self.red("'azlin-clock' is listed 'tested:' and no command names it", TESTED, others)

    def test_an_app_that_we_ship_is_never_kept_back(self):
        # with a command and without: the line itself is wrong
        for commands in (None, [name for name in MEMBERS if name != "azlin-notes"]):
            self.red("'azlin-notes' is listed 'kept-back:' and is no app under kept_back", {**TESTED, "azlin-notes": "kept-back"}, commands)

    def test_what_is_in_another_list_or_no_app_at_all_is_never_kept_back(self):
        for name in ("azlin-selftest", "azlin-pim", "clock"):
            self.red(f"'{name}' is listed 'kept-back:' and is no app under kept_back", {**TESTED, name: "kept-back"})

    def test_an_app_that_is_offered_again_is_red_until_its_tests_run(self):
        offered = OFFERED.replace('    "AzClock", # and not "AzNotes"\n', "").replace('["AzNotes"]', '["AzNotes", "AzClock"]')
        self.red("'azlin-clock' is listed 'kept-back:' and is no app under kept_back", {**TESTED, "azlin-clock": "kept-back"}, offered=offered)

    def test_a_line_too_many_is_red(self):
        self.red("'azlin-clock' is in MORE THAN ONE list", TESTED, extra="kept-back: azlin-clock   # why\n")
        self.red("'azlin-maps' is listed in scripts/workspace_test_members.txt but is not a workspace member", TESTED, extra="kept-back: azlin-maps   # gone\n")

    def test_a_list_of_the_offered_apps_that_cannot_be_read_is_red(self):
        self.red("this script cannot judge", TESTED, offered="schema = 1\n")

    def test_a_list_in_one_line_ends_where_it_ends(self):
        offered = 'schema = 1\nkept_back = ["AzClock"]\ndesktop = [\n    "AzNotes",\n]\n'
        self.red("'azlin-notes' is listed 'kept-back:'", {**TESTED, "azlin-notes": "kept-back"}, offered=offered)


if __name__ == "__main__":
    unittest.main()
