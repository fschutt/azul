#!/usr/bin/env python3
"""Tests of scripts/ci/rustup_components.sh, with a stand-in for rustup that fails a number of times first."""

import os
import pathlib
import stat
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "ci" / "rustup_components.sh"

# The stand-in counts its calls in a file and fails the first `FAILS` of them with the message of the real conflict.
RUSTUP = """#!/usr/bin/env bash
echo "$@" >> "$COUNT_FILE"
calls=$(wc -l < "$COUNT_FILE")
if [ "$calls" -le "$FAILS" ]; then
  echo "info: rolling back changes" >&2
  echo "error: failed to install component: 'rustfmt-preview-x86_64-unknown-linux-gnu', detected conflict: 'bin/cargo-fmt'" >&2
  exit 1
fi
"""


class RustupComponents(unittest.TestCase):
    def run_script(self, fails, tries=None):
        tmp = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(lambda: __import__("shutil").rmtree(tmp, ignore_errors=True))
        bin_dir = tmp / "bin"
        bin_dir.mkdir()
        rustup = bin_dir / "rustup"
        rustup.write_text(RUSTUP, encoding="utf-8")
        rustup.chmod(rustup.stat().st_mode | stat.S_IXUSR)
        count = tmp / "calls"
        count.write_text("", encoding="utf-8")
        env = dict(os.environ)
        env.update({"PATH": "%s:%s" % (bin_dir, os.environ["PATH"]), "COUNT_FILE": str(count), "FAILS": str(fails), "RUSTUP_COMPONENTS_PAUSE": "0"})
        if tries is not None:
            env["RUSTUP_COMPONENTS_TRIES"] = str(tries)
        done = subprocess.run(["bash", str(SCRIPT)], env=env, capture_output=True, text=True, timeout=60, check=False)
        calls = count.read_text(encoding="utf-8").splitlines()
        return done, calls

    def test_the_components_are_fetched_once_when_rustup_works(self):
        done, calls = self.run_script(fails=0)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(calls, ["component add clippy rustfmt"])

    def test_a_rollback_is_tried_again(self):
        done, calls = self.run_script(fails=2)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(len(calls), 3)
        self.assertIn("try 1 of 4", done.stderr)
        self.assertIn("try 2 of 4", done.stderr)

    def test_it_gives_up_after_the_tries_and_fails_loudly(self):
        done, calls = self.run_script(fails=99, tries=3)
        self.assertEqual(done.returncode, 1)
        self.assertEqual(len(calls), 3)
        self.assertIn("giving up after 3 tries", done.stderr)


if __name__ == "__main__":
    unittest.main()
