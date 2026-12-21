#!/usr/bin/env python3
"""deploy-test.py: tests deploy.sh with stand-ins for npx, node, curl and python3. No network, no wrangler, no deploy.

A key that is not the release key, a dry run that drops a binding or a live version without an id stops before anything is live. After the deploy, a
wrangler that ends with an error, a lost binding and an address that answers wrong ten times bring the version of before back, by its id; one failed
connection does not, wherever it comes. The script ends with 0 only when every check was good. install-scripts.json is what it was in every case."""
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
GOOD = "env.LIMITER (1200 requests/60s)      Rate Limit"
BAD = 'Unexpected fields found in top-level field: "ratelimitz"\nNo bindings found.'


class DeployTest(unittest.TestCase):
    def deploy(self, dry=GOOD, live=GOOD, key_ok=True, curl="ok", deploy_code=0, goes_live=True, before="v-old", rollback="works", **more):
        """(exit code, output, the calls of wrangler without the questions for the live version, install-scripts.json, the live version) of one run."""
        with tempfile.TemporaryDirectory() as folder:
            root = pathlib.Path(folder)
            worker = root / "libs/azci-tools/worker"
            worker.mkdir(parents=True)
            (root / ".github/workflows").mkdir(parents=True)
            (root / ".github/workflows/tools-worker.yml").write_text("npx --yes wrangler@4.168.0 deploy\n")
            shutil.copy(HERE / "deploy.sh", worker)
            (worker / "prepare-install.sh").write_text("echo '{\"ci.azlin.io\": {}}' > install-scripts.json\n")
            (worker / "install-scripts.json").write_text("{}\n")
            stubs, calls, version = root / "stubs", root / "calls", root / "version"
            stubs.mkdir()
            calls.write_text("")
            version.write_text(before)
            answer = 'case "$*" in *tools.azlin.io/install.sh*) printf 405 ;; *) printf 200 ;; esac'
            stub = {
                "npx": f"""shift 2
case "$*" in
  "deployments status --json"*) [ -s {version} ] || exit 1; printf '{{"versions": [{{"version_id": "%s", "percentage": 100}}]}}' "$(cat {version})"; exit 0 ;;
esac
echo "$*" >> {calls}
case "$*" in
  *--dry-run*) printf "%s\\n" "$DRY" ;;
  deploy*) printf "%s\\n" "$LIVE"; {f"printf v-new > {version};" if goes_live else ""} exit {deploy_code} ;;
  rollback*) {dict(works=f'printf %s "$2" > {version}', silent=":", fails="exit 1")[rollback]} ;;
esac""",
                "node": "exit 0",
                "python3": f'case "$*" in *release_check.py*) echo "release_check $*" >> {root}/checks; exit {0 if key_ok else 1} ;; *) exec {sys.executable} "$@" ;; esac',
                "sleep": "exit 0",
                "curl": {
                    "ok": answer,
                    "down": "printf 500",
                    "offline": "printf 000; exit 6",
                }.get(curl) or f"""n=$(cat {root}/n 2>/dev/null || echo 0); n=$((n + 1)); echo $n > {root}/n
[ $n != {curl} ] || {{ printf 000; exit 56; }}
{answer}""",
            }
            for name, text in stub.items():
                (stubs / name).write_text("#!/bin/bash\n" + text + "\n")
                (stubs / name).chmod(0o755)
            env = {"PATH": f"{stubs}:/usr/bin:/bin", "HOME": folder, "TMPDIR": folder, "DRY": dry, "LIVE": live, "INSTALL_PUBLIC_KEY": "ab",
                   "CLOUDFLARE_API_TOKEN": "t", "CLOUDFLARE_ACCOUNT_ID": "a", "TOOL_STORE_URL": "u", "TOOL_STORE_TOKEN": "s", **more}
            run = subprocess.run(["bash", str(worker / "deploy.sh")], env=env, capture_output=True, text=True, timeout=120)
            self.checks = (root / "checks").read_text()
            return run.returncode, run.stdout + run.stderr, calls.read_text().splitlines(), (worker / "install-scripts.json").read_text(), version.read_text()

    def test_a_good_run_deploys_once_after_a_dry_run(self):
        code, said, calls, scripts, live = self.deploy()
        self.assertEqual((code, live), (0, "v-new"), said)
        self.assertEqual(["--dry-run" in c for c in calls], [True, False])
        self.assertEqual(scripts, "{}\n")
        self.assertIn("before: v-old", said)

    def test_another_key_stops_before_wrangler(self):
        code, said, calls, scripts, live = self.deploy(key_ok=False)
        self.assertNotEqual(code, 0)
        self.assertEqual((calls, live), ([], "v-old"), said)
        self.assertEqual(scripts, "{}\n")
        self.assertIn("DEPLOY_REPAIR=1", said)

    def test_a_repair_checks_the_key_and_not_the_live_worker(self):
        code, said, _, _, live = self.deploy(DEPLOY_REPAIR="1")
        self.assertEqual((code, live), (0, "v-new"), said)
        self.assertTrue(self.checks.strip().endswith(" key"), self.checks)
        self.assertNotEqual(self.deploy(DEPLOY_REPAIR="1", key_ok=False)[0], 0)

    def test_a_dropped_binding_stops_at_the_dry_run(self):
        for dry in (BAD, "No bindings found.", "Your Worker has access to the following bindings:"):
            code, said, calls, _, live = self.deploy(dry=dry)
            self.assertNotEqual(code, 0)
            self.assertEqual(live, "v-old")
            self.assertTrue(calls and all("--dry-run" in c for c in calls), said)

    def test_without_the_id_of_the_live_version_nothing_goes_live(self):
        code, said, calls, _, live = self.deploy(before="")
        self.assertNotEqual(code, 0)
        self.assertEqual(live, "")
        self.assertTrue(all("--dry-run" in c for c in calls), said)

    def test_a_check_that_fails_after_the_deploy_brings_the_old_version_back(self):
        for kind in ({"live": BAD}, {"curl": "down"}, {"deploy_code": 1}):
            code, said, calls, scripts, live = self.deploy(**kind)
            self.assertEqual((code, live), (1, "v-old"), said)
            self.assertEqual(calls[-1].split()[:2], ["rollback", "v-old"], said)
            self.assertIn("v-old is live again", said)
            self.assertEqual(scripts, "{}\n")

    def test_a_deploy_that_never_went_live_is_not_rolled_back(self):
        code, said, calls, _, live = self.deploy(deploy_code=1, goes_live=False)
        self.assertEqual((code, live), (1, "v-old"), said)
        self.assertFalse(any(c.startswith("rollback") for c in calls), said)

    def test_a_rollback_that_does_nothing_is_said(self):
        for how in ("silent", "fails"):
            code, said, calls, _, live = self.deploy(curl="down", rollback=how)
            self.assertEqual((code, live), (1, "v-new"), said)
            self.assertIn("THE ROLLBACK FAILED", said)
            self.assertEqual(sum(c.startswith("rollback") for c in calls), 3)

    def test_one_reset_connection_is_tried_again_wherever_it_comes(self):
        for at in range(1, 9):
            code, said, calls, _, live = self.deploy(curl=at)
            self.assertEqual((code, live), (0, "v-new"), f"{at}: {said}")
            self.assertFalse(any(c.startswith("rollback") for c in calls))

    def test_a_machine_without_a_network_cannot_judge_the_new_version(self):
        code, said, calls, _, live = self.deploy(curl="offline")
        self.assertEqual((code, live), (1, "v-new"), said)
        self.assertIn("LIVE AND UNCHECKED", said)
        self.assertIn("rollback v-old", said)
        self.assertFalse(any(c.startswith("rollback") for c in calls))


if __name__ == "__main__":
    unittest.main()
