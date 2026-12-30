#!/usr/bin/env python3
"""Tests of scripts/release_keys.py and of its place in scripts/demo_build.py (stdlib only).

    python3 scripts/test_release_keys.py
"""
import argparse
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest
import zipfile
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import demo_apps  # noqa: E402
import demo_build  # noqa: E402
import release_keys as rk  # noqa: E402

OTHER = "ab" * 2624


class Keys(unittest.TestCase):
    def test_both_variables_get_the_key_of_the_file(self):
        key = rk.release_key()
        self.assertEqual(rk.environment(given={}), {"AZCI_RELEASE_PUBLIC_KEY": key, "AZPROXY_RELEASE_PUBLIC_KEY": key})
        self.assertEqual(rk.environment(given={"AZCI_RELEASE_PUBLIC_KEY": key + "\n"})["AZCI_RELEASE_PUBLIC_KEY"], key)

    def test_a_script_gets_the_key_alone_and_nothing_that_a_shell_has_to_run(self):
        clean = {n: v for n, v in os.environ.items() if n not in rk.VARIABLES}
        run = lambda env: subprocess.run([sys.executable, "-I", rk.__file__, "key"], capture_output=True, text=True, env=env)
        said = run(clean)
        self.assertEqual((said.returncode, said.stdout), (0, rk.release_key() + "\n"))
        refused = run({**clean, rk.VARIABLES[0]: OTHER})
        self.assertEqual((refused.returncode, refused.stdout), (1, ""), "a build that ships does not take the key of a test bed")

    def test_a_test_key_in_the_environment_stops_a_build_that_ships(self):
        for name in rk.VARIABLES:
            with self.assertRaisesRegex(rk.NoKey, name):
                rk.environment(given={name: OTHER})
            self.assertEqual(rk.environment(shipped=False, given={name: OTHER})[name], OTHER, "a QA build brings its own")
            with self.assertRaises(rk.NoKey):
                rk.environment(shipped=False, given={name: "junk"})

    def test_a_key_file_that_is_none_is_said(self):
        with tempfile.TemporaryDirectory() as d:
            for text in ("", "zz", OTHER[:-2], OTHER.upper()):
                path = pathlib.Path(d) / "key.hex"
                path.write_text(text)
                with self.assertRaises(rk.NoKey):
                    rk.release_key(path)
            with self.assertRaises(rk.NoKey):
                rk.release_key(pathlib.Path(d) / "none")

    def test_the_crates_still_read_the_two_variables(self):
        """The names are written in two crates; a third one that reads such a variable has to be added here."""
        found = set()
        for path in (rk.ROOT / "libs").glob("*/src/**/*.rs"):
            found |= set(re.findall(r'option_env!\("([A-Z_]*RELEASE_PUBLIC_KEY)"\)', path.read_text(encoding="utf-8")))
        if not (rk.ROOT / "libs" / "azproxy" / "src").is_dir():
            self.skipTest("a sparse checkout")
        self.assertEqual(found, set(rk.VARIABLES))

    def test_azworkspace_is_an_app_that_needs_the_key(self):
        self.assertTrue(rk.fetches_programs("apps/workspace"))

    def test_a_program_and_an_apk_are_looked_into(self):
        key = rk.release_key()
        with tempfile.TemporaryDirectory() as d:
            good, bad, apk, empty = (pathlib.Path(d) / name for name in ("good", "bad", "a.apk", "b.apk"))
            good.write_bytes(b"\x7fELF" + key.encode() + b"\0")
            bad.write_bytes(b"\x7fELF" + key[:-1].encode() + b"\0")
            for path, content in ((apk, good.read_bytes()), (empty, bad.read_bytes())):
                with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
                    z.writestr("lib/arm64-v8a/libazworkspace.so", content)
            self.assertEqual((rk.missing(good), rk.missing(apk)), ("", ""))
            for path in (bad, empty):
                self.assertIn("neither azci nor azproxy", rk.missing(path))
            self.assertEqual((rk.main(["check", str(good)]), rk.main(["check", str(good), str(bad)])), (0, 1))


class Builds(unittest.TestCase):
    """The build of AzWorkspace with a cargo that writes what the test says."""

    def build(self, program):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            lib, exe = root / "libazul.a", root / "built"
            lib.write_bytes(b"!<arch>\n")
            exe.write_bytes(program)
            args = argparse.Namespace(out=str(root / "out"), results=str(root / "res"), leg="linux", lib=str(lib), apps="AzWorkspace", target="",
                                      deployment_target="", run_check=False, variant="", runtime="")
            job, envs = demo_build.Job(args), []

            def fake_cargo(cmd, env, tag):
                envs.append(env)
                jpath, epath = job.logs / f"{tag}.json", job.logs / f"{tag}.stderr.txt"
                jpath.write_text("")
                epath.write_text("")
                return 0, jpath, epath

            with mock.patch.object(job, "run_cargo", fake_cargo), mock.patch.object(demo_build, "strip_binary"), \
                    mock.patch.object(demo_build, "executable_of", return_value=str(exe)), mock.patch.dict("os.environ", {}, clear=False) as env:
                for name in rk.VARIABLES:
                    env.pop(name, None)
                demo_build.desktop(args, job)
            result = json.loads((root / "res" / "AzWorkspace.linux.result.json").read_text())
            return result, envs[0], (root / "out" / "AzWorkspace-linux").exists()

    def test_a_workspace_with_the_key_is_built_and_cargo_got_it(self):
        self.assertIn("AzWorkspace", [a["package"] for a in demo_apps.load()["app"]])
        result, env, staged = self.build(b"\x7fELF" + rk.release_key().encode())
        self.assertEqual((result["status"], staged), ("built", True))
        self.assertEqual({name: env[name] for name in rk.VARIABLES}, rk.environment(given={}))

    def test_a_workspace_without_the_key_is_no_build(self):
        result, _, staged = self.build(b"\x7fELF an app")
        self.assertEqual((result["status"], staged), ("failed", False))
        self.assertIn("neither azci nor azproxy", result["first_error"])

    def test_a_job_with_a_test_key_ends_before_cargo(self):
        with mock.patch.dict("os.environ", {rk.VARIABLES[0]: OTHER}):
            with self.assertRaisesRegex(SystemExit, "takes that one"):
                demo_build.release_key_env("")
            self.assertEqual(demo_build.release_key_env("desktop-e2e")[rk.VARIABLES[0]], OTHER)


if __name__ == "__main__":
    unittest.main(verbosity=2)
