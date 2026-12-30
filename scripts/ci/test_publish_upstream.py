#!/usr/bin/env python3
"""Tests of scripts/publish_upstream.sh with a stand-in for git: the token for the tap goes to git alone, and no other program can read it.

    python3 -I scripts/ci/test_publish_upstream.py"""
import json
import os
import pathlib
import subprocess
import tempfile
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parents[1] / "publish_upstream.sh"
TOKEN = "a-token-of-the-test"
# Writes its arguments down, then asks the helper of the arguments for the login, as git does.
GIT = r'''#!/bin/bash
python3 -I -c 'import json, sys; print(json.dumps(sys.argv[1:]))' "$@" >> "$CALLS"
for word in "$@"; do
  case "$word" in credential.helper=!*) sh -c "${word#credential.helper=!} get" >> "$LOGINS" ;; esac
done
'''


class Taps(unittest.TestCase):
    def test_the_token_is_in_no_argument_and_git_gets_it(self):
        with tempfile.TemporaryDirectory() as d:
            root = pathlib.Path(d)
            for name in ("bin", "site/ui/brew.git", "site/ui/scoop.git"):
                (root / name).mkdir(parents=True)
            (root / "bin/git").write_text(GIT)
            (root / "bin/git").chmod(0o755)
            env = {"PATH": f"{root / 'bin'}:{os.environ['PATH']}", "AZUL_TAP_PUSH_TOKEN": TOKEN, "CALLS": str(root / "calls"), "LOGINS": str(root / "logins")}
            done = subprocess.run(["bash", str(SCRIPT), str(root / "site"), "0.0.0"], env=env, capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
            self.assertNotIn(TOKEN, done.stdout + done.stderr)
            calls = [json.loads(line) for line in (root / "calls").read_text().splitlines()]
            self.assertEqual([call[-1] for call in calls], ["https://github.com/fschutt/homebrew-azul.git", "https://github.com/fschutt/scoop-azul.git"])
            self.assertNotIn(TOKEN, json.dumps(calls))
            self.assertEqual((root / "logins").read_text(), f"username=x-access-token\npassword={TOKEN}\n" * 2)


if __name__ == "__main__":
    unittest.main()
