#!/usr/bin/env python3
"""commands-test.py: the step `deploy` of commands.sh, with the real cloudflare.py against a stand-in for Cloudflare's API. No network, no deploy.

  python3 libs/azci-cache/commands-test.py
"""
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[1] / "scripts/workers/test"))
from mock_cloudflare import ACCOUNT, TOKEN, MockCloudflare

NAME = "azci-cache"


class Deploy(unittest.TestCase):
    def deploy(self, exists=True, status="200", fault=None, tests=0, **more):
        with tempfile.TemporaryDirectory() as folder, MockCloudflare() as mock:
            root = pathlib.Path(folder)
            self.old = mock.add(NAME, [{"name": x, "type": "ratelimit"} for x in ("LIMITER", "INDEX_LIMITER")]) if exists else None
            if exists:
                mock.domains = {"cache.azlin.io": NAME}
            mock.fault = fault or mock.fault
            stubs = root / "stubs"
            stubs.mkdir()
            real = subprocess.run(["node", "-p", "process.execPath"], capture_output=True, text=True, check=True).stdout.strip()
            for name, text in {
                "node": f'case "$1" in */test.mjs) env > {root}/env-test; exit {tests} ;; esac; exec "{real}" "$@"',
                "npx": f"touch {root}/npx; exit 1", "sleep": "exit 0",
                "curl": f"env > {root}/env-curl; printf {status}",
                "python3": f'exec {sys.executable} "$@"',
            }.items():
                (stubs / name).write_text("#!/bin/bash\n" + text + "\n")
                (stubs / name).chmod(0o755)
            env = {"PATH": f"{stubs}:/usr/bin:/bin", "HOME": folder, "AZLIN_WORKERS_TEST": mock.url, "CF_TOKEN": TOKEN, "CF_ACCOUNT": ACCOUNT, "URL": "libsql://a", "READ_TOKEN": "read-token",
                   "HITS_URL": "libsql://b", "HITS_TOKEN": "hits-token", "HIT_MARK_KEY": "mark-key", **more}
            run = subprocess.run(["bash", str(HERE / "commands.sh"), "deploy"], env=env, capture_output=True, text=True, timeout=120)
            said = run.stdout + run.stderr
            self.mock, self.live = mock, mock.scripts.get(NAME, {}).get("live")
            self.assertFalse((root / "npx").exists(), "a deploy starts nothing of npm")
            for text in [said] + [path.read_text() for path in root.glob("env-*")]:
                for secret in (TOKEN, "read-token", "hits-token", "mark-key"):
                    self.assertNotIn(secret, text)
            return run.returncode, said

    def secrets(self):
        return {x["name"]: x["text"] for x in self.mock.live(NAME)["bindings"] if x["type"] == "secret_text"}

    def test_the_version_goes_live_with_its_secrets_in_one_step(self):
        for exists in (True, False):
            code, said = self.deploy(exists)
            self.assertEqual(code, 0, said)
            self.assertNotEqual(self.live, self.old)
            self.assertEqual(self.secrets(), {"TURSO_READ_URL": "libsql://a", "TURSO_READ_TOKEN": "read-token", "TURSO_HITS_URL": "libsql://b", "TURSO_HITS_TOKEN": "hits-token", "HIT_MARK_KEY": "mark-key"})
            self.assertEqual(self.mock.domains, {"cache.azlin.io": NAME})
            self.assertEqual(self.mock.scripts[NAME]["crons"], ["23 3 * * *", "*/5 * * * *"])

    def test_without_the_counter_database_it_says_so(self):
        code, said = self.deploy(HITS_TOKEN="")
        self.assertEqual(code, 0, said)
        self.assertEqual(sorted(self.secrets()), ["TURSO_READ_TOKEN", "TURSO_READ_URL"])
        self.assertIn("counts no hit", said)

    def test_a_worker_that_does_not_answer_goes_back(self):
        code, said = self.deploy(status="502")
        self.assertEqual((code, self.live), (1, self.old), said)
        self.assertIn("gives no good answer", said)

    def test_what_fails_before_the_upload_changes_nothing(self):
        for more in ({"tests": 1}, {"READ_TOKEN": ""}, {"fault": lambda method, path: 403 if path.endswith("/deployments") else None}):
            code, said = self.deploy(**more)
            self.assertNotEqual(code, 0, said)
            self.assertEqual((self.mock.changes(), self.live), ([], self.old), said)


if __name__ == "__main__":
    unittest.main()
