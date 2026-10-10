#!/usr/bin/env python3
"""The fake azctl's own tests: what the E2E (azctl_gui_e2e.py) relies on it answering.

    python3 apps/azctl/e2e/test_fake_azctl.py

Every call AzCtl makes carries `--json --env <env>`, so the fake must tell commands apart by their
words, never by an argument that the environment also is (`dev`).
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
FAKE = os.path.join(HERE, "fake_azctl.py")


class FakeAzctl(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.mkdtemp(prefix="fake-azctl-test-")
        self.log = os.path.join(self.dir, "fake.log")

    def run_fake(self, *args, env="dev"):
        out = subprocess.run(
            [sys.executable, FAKE, "--json", "--env", env] + list(args),
            capture_output=True, text=True, timeout=60,
            env=dict(os.environ, AZCTL_FAKE_LOG=self.log))
        return json.loads(out.stdout)

    def event_ids(self, doc):
        return [e["id"] for e in doc["events"]]

    def test_a_second_logs_read_brings_the_newer_event_on_dev(self):
        first = self.run_fake("logs", "--since", "24h")
        self.assertNotIn(18, self.event_ids(first), "the first read: the fixture as it is")
        again = self.run_fake("logs", "--since", "24h")
        self.assertIn(18, self.event_ids(again), "a refresh: the fleet logged on meanwhile")

    def test_the_local_environments_logs_and_the_light_are_no_logs_reads(self):
        self.run_fake("dev", "logs", "--lines", "12")
        self.run_fake("dev", "status", "--quick")
        first = self.run_fake("logs", "--since", "24h")
        self.assertNotIn(18, self.event_ids(first), "dev logs is not the Logs page's read")

    def test_a_follow_is_no_read_either(self):
        with open(self.log, "w", encoding="utf-8") as f:
            f.write(json.dumps(["--json", "--env", "dev", "logs", "--follow"]) + "\n")
        first = self.run_fake("logs", "--since", "24h")
        self.assertNotIn(18, self.event_ids(first))

    def test_cash_by_post_reads_its_code_and_plans_before_it_runs(self):
        code = "AZC1-AAAQ-EAYE-AUDA-OCAJ-BIFQ-YDIO-B4AA-ABFE-IVKV-F3QG-5NDF-5KZK-SMTY-I"
        shown = self.run_fake("payments", "cash", "show", code)
        self.assertEqual(shown["command"], "payments cash show")
        self.assertTrue(shown["can_activate"])
        plan = self.run_fake("payments", "cash", "activate", code, "--received", "1188",
                             "--accept-short", "--dry-run")
        self.assertEqual(plan["action"], "payments cash activate")
        self.assertTrue(plan["dry_run"])
        done = self.run_fake("payments", "cash", "activate", code, "--received", "1188", "--yes")
        self.assertTrue(done["done"])
        rejected = self.run_fake("payments", "cash", "reject", code, "--reason", "empty",
                                 "--dry-run")
        self.assertTrue(rejected["destructive"])

    def test_a_ban_and_a_deletion_plan_before_they_run(self):
        plan = self.run_fake("drives", "ban", "d_7f3a", "--reason", "spam", "--grace", "48",
                             "--dry-run")
        self.assertEqual(plan["action"], "drives ban")
        self.assertTrue(plan["destructive"])
        gone = self.run_fake("drives", "delete-objects", "d_7f3a", "--key", "data/ab/1",
                             "--reason", "reported", "--dry-run")
        self.assertEqual(gone["action"], "drives delete-objects")
        lifted = self.run_fake("drives", "unban", "d_7f3a", "--yes")
        self.assertTrue(lifted["done"])


if __name__ == "__main__":
    unittest.main()
