#!/usr/bin/env python3
"""deploy-test.py: tests deploy.sh with the real cloudflare.py against a stand-in for Cloudflare's API, and stand-ins for node, curl and release_check.py.
No network, no deploy.

A key that is not the release key, a binding that would be lost or a live version without an id stops before anything is live. After the deploy, an error of
Cloudflare and an address that answers wrong ten times bring the version of before back, by its id; one failed connection does not, wherever it comes. The
script ends with 0 only when every check was good. install-scripts.json is what it was in every case. No program but cloudflare.py finds the token."""
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
sys.path.insert(0, str(REPO / "scripts/workers/test"))
from mock_cloudflare import ACCOUNT, TOKEN, MockCloudflare

NAME = "azci-tools"
ADDRESSES = ("tools.azlin.io", "ci.azlin.io", "proxy.azlin.io")
STORE = "store-token-of-the-test"


class DeployTest(unittest.TestCase):
    def deploy(self, config=lambda text: text, key_ok=True, curl="ok", fault=None, exists=True, **more):
        """(exit code, output, the changes at Cloudflare, install-scripts.json) of one run. `self.old` and `self.live` are ids of versions."""
        with tempfile.TemporaryDirectory() as folder, MockCloudflare() as mock:
            root = pathlib.Path(folder)
            worker = root / "libs/azci-tools/worker"
            worker.mkdir(parents=True)
            (root / "scripts/workers").mkdir(parents=True)
            shutil.copy(REPO / "scripts/workers/cloudflare.py", root / "scripts/workers")
            shutil.copy(HERE / "deploy.sh", worker)
            (worker / "wrangler.toml").write_text(config((HERE / "wrangler.toml").read_text()))
            (worker / "worker.mjs").write_text('import scripts from "./install-scripts.json" with { type: "json" };\nexport default { fetch: () => Response.json(scripts) };\n')
            (worker / "prepare-install.sh").write_text(f"env > {root}/env-prepare; echo '{{\"ci.azlin.io\": {{}}}}' > install-scripts.json\n")
            (worker / "install-scripts.json").write_text("{}\n")
            self.old = None
            if exists:
                self.old = mock.add(NAME, [{"name": "LIMITER", "type": "ratelimit"}, {"name": "TOOL_STORE_TOKEN", "type": "secret_text", "text": "s"}])
                mock.domains = {x: NAME for x in ADDRESSES}
            mock.fault = fault or mock.fault
            stubs = root / "stubs"
            stubs.mkdir()
            (root / "checks").write_text("")
            answer = 'case "$*" in *tools.azlin.io/install.sh*) printf 405 ;; *) printf 200 ;; esac'
            stub = {
                "node": f'env > "{root}/env-node-$1"',
                "npx": f"touch {root}/npx; exit 1",
                "python3": f'case "$*" in *release_check.py*) env > {root}/env-check; echo "release_check $*" >> {root}/checks; exit {0 if key_ok else 1} ;; *) exec {sys.executable} "$@" ;; esac',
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
            env = {"PATH": f"{stubs}:/usr/bin:/bin", "HOME": folder, "TMPDIR": folder, "AZLIN_WORKERS_TEST": mock.url, "INSTALL_PUBLIC_KEY": "ab",
                   "CLOUDFLARE_API_TOKEN": TOKEN, "CLOUDFLARE_ACCOUNT_ID": ACCOUNT, "TOOL_STORE_URL": "u", "TOOL_STORE_TOKEN": STORE, **more}
            run = subprocess.run(["bash", str(worker / "deploy.sh")], env=env, capture_output=True, text=True, timeout=120)
            said = run.stdout + run.stderr
            self.checks = (root / "checks").read_text()
            self.live = mock.scripts.get(NAME, {}).get("live")
            self.mock = mock
            seen = {path.name: path.read_text() for path in root.glob("env-*")}
            self.assertFalse((root / "npx").exists(), "a deploy starts nothing of npm")
            for name, text in seen.items():
                self.assertNotIn(TOKEN, text, f"{name} finds the token for Cloudflare")
                self.assertEqual(STORE in text, name == "env-node-test.mjs", f"{name} and the token of the store")
            self.assertNotIn(TOKEN, said)
            self.assertNotIn(STORE, said)
            return run.returncode, said, mock.changes(), (worker / "install-scripts.json").read_text()

    def uploads(self, changes):
        return [path for _, path in changes if path.endswith("/versions")]

    def assert_back(self, code, said, changes):
        self.assertEqual((code, self.live), (1, self.old), said)
        self.assertEqual(changes[-1], ("POST", f"/workers/scripts/{NAME}/deployments"), said)
        self.assertIn(f"{self.old} is live again", said)

    def test_a_good_run_uploads_the_scripts_of_this_run_once(self):
        code, said, changes, scripts = self.deploy()
        self.assertEqual(code, 0, said)
        self.assertNotEqual(self.live, self.old)
        self.assertEqual(len(self.uploads(changes)), 1)
        live = self.mock.live(NAME)
        self.assertIn(b"ci.azlin.io", live["modules"]["install-scripts.json.mjs"][1])
        self.assertIn("TOOL_STORE_TOKEN", [x["name"] for x in live["bindings"]], "a secret of the live version stays")
        self.assertEqual(scripts, "{}\n")
        self.assertIn(f"before: {self.old}", said)

    def test_another_key_stops_before_the_upload(self):
        code, said, changes, scripts = self.deploy(key_ok=False)
        self.assertNotEqual(code, 0)
        self.assertEqual((changes, self.live), ([], self.old), said)
        self.assertEqual(scripts, "{}\n")
        self.assertIn("DEPLOY_REPAIR=1", said)

    def test_a_repair_checks_the_key_and_not_the_live_worker(self):
        code, said, _, _ = self.deploy(DEPLOY_REPAIR="1")
        self.assertEqual(code, 0, said)
        self.assertTrue(self.checks.strip().endswith(" key"), self.checks)
        self.assertNotEqual(self.deploy(DEPLOY_REPAIR="1", key_ok=False)[0], 0)

    def test_a_binding_that_would_be_lost_stops_before_the_upload(self):
        for change, words in ((lambda text: text.replace("[[ratelimits]]", "[[ratelimitz]]").replace("[ratelimits.simple]", "[ratelimitz.simple]"), "does not know the field ratelimitz"),
                              (lambda text: text.split("[[ratelimits]]")[0], "no LIMITER binding"), (lambda text: text.replace('"LIMITER"', '"LIMITED"'), "no LIMITER binding")):
            code, said, changes, _ = self.deploy(config=change)
            self.assertNotEqual(code, 0)
            self.assertEqual((changes, self.live), ([], self.old), said)
            self.assertIn(words, said)

    def test_without_the_id_of_the_live_version_nothing_goes_live(self):
        code, said, changes, _ = self.deploy(exists=False)
        self.assertNotEqual(code, 0)
        self.assertEqual(changes, [], said)
        self.assertIn("no way back", said)

    def test_a_check_that_fails_after_the_deploy_brings_the_old_version_back(self):
        code, said, changes, scripts = self.deploy(curl="down")
        self.assert_back(code, said, changes)
        self.assertEqual(scripts, "{}\n")
        # the version is live, and one of its settings is refused after that
        self.assert_back(*self.deploy(fault=lambda method, path: 400 if path.endswith("/script-settings") else None)[:3])

    def test_a_deploy_that_never_went_live_is_not_rolled_back(self):
        code, said, changes, _ = self.deploy(fault=lambda method, path: 400 if "/versions?" in path else None)
        self.assertEqual((code, self.live), (1, self.old), said)
        self.assertFalse([path for _, path in changes if path.endswith("/deployments")], said)

    def test_a_rollback_that_fails_is_said(self):
        code, said, changes, _ = self.deploy(curl="down", fault=lambda method, path: 400 if path.endswith("?force=true") else None)
        self.assertEqual(code, 1)
        self.assertNotEqual(self.live, self.old)
        self.assertIn("THE ROLLBACK FAILED", said)
        self.assertIn(f"cloudflare.py go-to {NAME} {self.old}", said)

    def test_one_reset_connection_is_tried_again_wherever_it_comes(self):
        for at in range(1, 9):
            code, said, _, _ = self.deploy(curl=at)
            self.assertEqual(code, 0, f"{at}: {said}")
            self.assertNotEqual(self.live, self.old)

    def test_a_machine_without_a_network_cannot_judge_the_new_version(self):
        code, said, _, _ = self.deploy(curl="offline")
        self.assertEqual(code, 1, said)
        self.assertNotEqual(self.live, self.old)
        self.assertIn("LIVE AND UNCHECKED", said)
        self.assertIn(f"go-to {NAME} {self.old}", said)


if __name__ == "__main__":
    unittest.main()
