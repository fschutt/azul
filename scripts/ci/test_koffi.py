#!/usr/bin/env python3
"""Tests of scripts/ci/koffi.sh with stand-ins for curl and npm: a package with other bytes is never handed to npm.

    python3 -I scripts/ci/test_koffi.py"""
import os
import pathlib
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "koffi.sh"
CURL = '#!/bin/bash\nwhile [ "$1" != -o ]; do shift; done\necho "another package" > "$2"\n'
NPM = '#!/bin/bash\necho called > "$NPM_SEEN"\n'


class Koffi(unittest.TestCase):
    def run_script(self, root):
        (root / "bin").mkdir()
        for name, text in (("curl", CURL), ("npm", NPM)):
            (root / "bin" / name).write_text(text)
            (root / "bin" / name).chmod(0o755)
        env = {"PATH": f"{root / 'bin'}:{os.environ['PATH']}", "TMPDIR": str(root), "NPM_SEEN": str(root / "npm-seen")}
        return subprocess.run(["bash", str(SCRIPT), str(root / "app")], env=env, capture_output=True, text=True)

    def test_another_package_is_refused_before_npm_sees_it(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "app").mkdir()
            done = self.run_script(root)
            self.assertNotEqual(done.returncode, 0)
            self.assertIn("another koffi", done.stderr)
            self.assertFalse((root / "npm-seen").exists())

    def test_a_folder_that_has_it_already_stays_as_it_is(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            (root / "app/node_modules/koffi").mkdir(parents=True)
            self.assertEqual(self.run_script(root).returncode, 0)
            self.assertFalse((root / "npm-seen").exists())


if __name__ == "__main__":
    unittest.main()
