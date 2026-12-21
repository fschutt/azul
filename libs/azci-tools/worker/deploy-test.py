#!/usr/bin/env python3
"""deploy-test.py: tests deploy.sh with stand-ins for npx, node, curl and python3. No network, no wrangler, no deploy.

A key that is not the release key, or a dry run that drops a binding, stops before anything is live; a check that fails after the deploy rolls it back;
one failed connection does not end the script; install-scripts.json is what it was, however the script ends."""
import os
import pathlib
import shutil
import subprocess
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
GOOD = "env.LIMITER (1200 requests/60s)      Rate Limit"
BAD = 'Unexpected fields found in top-level field: "ratelimitz"\nNo bindings found.'


class DeployTest(unittest.TestCase):
    def deploy(self, dry=GOOD, live=GOOD, key_ok=True, curl="ok"):
        """(exit code, output, the calls of wrangler, install-scripts.json) of one run."""
        with tempfile.TemporaryDirectory() as folder:
            root = pathlib.Path(folder)
            worker = root / "libs/azci-tools/worker"
            worker.mkdir(parents=True)
            (root / ".github/workflows").mkdir(parents=True)
            (root / ".github/workflows/tools-worker.yml").write_text("npx --yes wrangler@4.168.0 deploy\n")
            shutil.copy(HERE / "deploy.sh", worker)
            (worker / "prepare-install.sh").write_text("echo '{\"ci.azlin.io\": {}}' > install-scripts.json\n")
            (worker / "install-scripts.json").write_text("{}\n")
            stubs, calls = root / "stubs", root / "calls"
            stubs.mkdir()
            calls.write_text("")
            stub = {
                "npx": f'shift 2\necho "$*" >> {calls}\ncase "$*" in *--dry-run*) printf "%s\\n" "$DRY" ;; deploy*) printf "%s\\n" "$LIVE" ;; esac',
                "node": "exit 0",
                "python3": f"exit {0 if key_ok else 1}",
                "sleep": "exit 0",
                "curl": {
                    "ok": 'case "$*" in *tools.azlin.io/install.sh*) printf 405 ;; *) printf 200 ;; esac',
                    # the first call fails as a reset connection does, the others answer
                    "once": f'if [ ! -e {root}/failed ]; then touch {root}/failed; printf 000; exit 56; fi\ncase "$*" in *tools.azlin.io/install.sh*) printf 405 ;; *) printf 200 ;; esac',
                    "down": "printf 500",
                }[curl],
            }
            for name, text in stub.items():
                (stubs / name).write_text("#!/bin/bash\n" + text + "\n")
                (stubs / name).chmod(0o755)
            env = {"PATH": f"{stubs}:/usr/bin:/bin", "HOME": folder, "TMPDIR": folder, "DRY": dry, "LIVE": live, "INSTALL_PUBLIC_KEY": "ab",
                   "CLOUDFLARE_API_TOKEN": "t", "CLOUDFLARE_ACCOUNT_ID": "a", "TOOL_STORE_URL": "u", "TOOL_STORE_TOKEN": "s"}
            run = subprocess.run(["bash", str(worker / "deploy.sh")], env=env, capture_output=True, text=True, timeout=120)
            return run.returncode, run.stdout + run.stderr, calls.read_text().splitlines(), (worker / "install-scripts.json").read_text()

    def test_a_good_run_deploys_once_after_a_dry_run(self):
        code, said, calls, scripts = self.deploy()
        self.assertEqual(code, 0, said)
        self.assertEqual(["--dry-run" in c for c in calls], [True, False])
        self.assertEqual(scripts, "{}\n")

    def test_another_key_stops_before_wrangler(self):
        code, said, calls, scripts = self.deploy(key_ok=False)
        self.assertNotEqual(code, 0)
        self.assertEqual(calls, [], said)
        self.assertEqual(scripts, "{}\n")

    def test_a_dropped_binding_stops_at_the_dry_run(self):
        for dry in (BAD, "No bindings found.", "Your Worker has access to the following bindings:"):
            code, said, calls, _ = self.deploy(dry=dry)
            self.assertNotEqual(code, 0)
            self.assertTrue(calls and all("--dry-run" in c for c in calls), said)

    def test_a_check_that_fails_after_the_deploy_rolls_back(self):
        for kind in ({"live": BAD}, {"curl": "down"}):
            code, said, calls, scripts = self.deploy(**kind)
            self.assertNotEqual(code, 0)
            self.assertTrue(calls[-1].startswith("rollback --yes"), said)
            self.assertEqual(scripts, "{}\n")

    def test_one_reset_connection_is_tried_again(self):
        code, said, calls, _ = self.deploy(curl="once")
        self.assertEqual(code, 0, said)
        self.assertFalse(any(c.startswith("rollback") for c in calls))


if __name__ == "__main__":
    unittest.main()
