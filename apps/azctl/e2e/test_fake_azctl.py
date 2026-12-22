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

    def run_fake(self, *args, env="dev", **extra):
        out = subprocess.run(
            [sys.executable, FAKE, "--json", "--env", env] + list(args),
            capture_output=True, text=True, timeout=60,
            env=dict(os.environ, AZCTL_FAKE_LOG=self.log, **extra))
        return json.loads(out.stdout)

    def test_fresh_moves_every_time_of_the_fixtures_to_now_and_keeps_their_order(self):
        import time
        plain = self.run_fake("logs")
        fresh = self.run_fake("logs", AZCTL_FAKE_FRESH="1")
        self.assertLess(plain["events"][0]["at"], 1_760_000_000, "without the switch the fixtures are as they are")
        now = time.time()
        for event in fresh["events"]:
            self.assertGreater(event["at"], now - 3 * 86400, event)
            self.assertLess(event["at"], now + 60, event)
        # (a second read of the logs brings one more, newer event: the first ones are the fixture's)
        self.assertEqual([e["at"] - fresh["events"][0]["at"] for e in fresh["events"][:3]],
                         [e["at"] - plain["events"][0]["at"] for e in plain["events"][:3]],
                         "the times keep their distances")
        self.assertGreater(fresh["events"][3]["at"], fresh["events"][2]["at"], "the new event stays the newest")

    def test_fresh_moves_the_price_and_finance_fixtures_by_their_own_now(self):
        """Those fixtures were made a year after the others: one shift for all would put their dates in the
        future (a price version "from" next November)."""
        import time
        now = time.time()
        for words in (("prices", "show"), ("finance", "summary")):
            fresh = self.run_fake(*words, AZCTL_FAKE_FRESH="1")
            self.assertLess(abs(fresh["at"] - now), 2 * 3600, words)
        prices = self.run_fake("prices", "show", AZCTL_FAKE_FRESH="1")
        for draft in prices["drafts"]:
            self.assertLess(draft["updated_at"], now + 60, draft["name"])

    def test_a_kept_environment_after_a_restart_is_down_until_a_start(self):
        down = dict(AZCTL_FAKE_DEV="down")
        quick = self.run_fake("dev", "status", "--quick", **down)
        self.assertEqual(quick["state"], "down")
        self.assertFalse(any(n["alive"] for n in quick["nodes"]))
        status = self.run_fake("status", **down)
        self.assertEqual(status["error"]["kind"], "unreachable")
        self.assertEqual(status["error"]["peer"], "control_db")
        self.assertEqual(status["error"]["address"], "127.0.0.1:8080")
        self.assertIn("blocks", self.run_fake("block", "placement"))
        self.run_fake("dev", "up", **down)
        self.assertEqual(self.run_fake("dev", "status", "--quick", **down)["state"], "running")

    def event_ids(self, doc):
        return [e["id"] for e in doc["events"]]

    def test_the_prices_reads_and_actions_answer_their_fixtures(self):
        show = self.run_fake("prices", "show")
        self.assertEqual(show["command"], "prices show")
        self.assertEqual(show["active"]["version"], 1)
        plan = self.run_fake("prices", "plan", "default")
        self.assertEqual(plan["version"], 2)
        compute = self.run_fake("prices", "compute", "--floor-fill", "30",
                                "--undercut", "200GB:25,2TB:10")
        self.assertEqual(len(compute["tiers"]), 12)
        planned = self.run_fake("prices", "apply", "default", "--dry-run")
        self.assertTrue(planned["dry_run"])
        self.assertEqual(planned["action"], "prices apply")
        done = self.run_fake("prices", "apply", "default", "--yes")
        self.assertTrue(done["done"])
        seeded = self.run_fake("prices", "draft", "seed", "--dry-run")
        self.assertEqual(seeded["action"], "prices draft seed")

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

    def test_every_coverage_view_has_its_document(self):
        for args, command in [
            (("audit", "--days", "30"), "audit"),
            (("drives", "bans"), "drives bans"),
            (("payments", "cash", "list"), "payments cash list"),
            (("voucher", "list"), "voucher list"),
            (("cert", "status"), "cert status"),
            (("dns", "failover", "status"), "dns failover status"),
            (("node-config",), "node-config"),
            (("bucket", "list"), "bucket list"),
            (("block", "placement"), "block placement"),
        ]:
            doc = self.run_fake(*args)
            self.assertEqual(doc["command"], command, args)
            self.assertNotIn("error", doc, args)
        lines = self.run_fake("node", "logs", "n1")
        self.assertEqual(len(lines["lines"]), 3)
        boots = self.run_fake("node", "logs", "n1", "--boot")
        self.assertEqual(len(boots["boots"]), 2)
        self.assertEqual(boots["node"], "n1")

    def test_the_failover_switch_and_the_renewal_job_plan_before_they_run(self):
        for words, action in [
            (("dns", "failover", "enable"), "dns failover enable"),
            (("dns", "failover", "disable"), "dns failover disable"),
            (("cert", "schedule"), "cert schedule"),
        ]:
            plan = self.run_fake(*words, "--dry-run")
            self.assertEqual(plan["action"], action)
            self.assertTrue(plan["dry_run"])
            done = self.run_fake(*words, "--yes")
            self.assertTrue(done["done"])
            asked = self.run_fake(*words)
            self.assertEqual(asked["error"]["kind"], "needs_confirmation")

    def test_the_alerts_list_and_its_buttons_answer_without_a_confirm(self):
        listed = self.run_fake("alerts", "list")
        self.assertEqual(listed["command"], "alerts list")
        self.assertEqual([a["key"] for a in listed["open"]], ["block-down:b1", "node-down:n3"])
        for words in (["alerts", "test"],
                      ["alerts", "mute", "node-down", "--for", "2h", "--node", "3"],
                      ["alerts", "unmute", "node-down", "--node", "3"]):
            done = self.run_fake(*words)
            self.assertEqual(done["command"], " ".join(words[:2]))
            self.assertTrue(done["done"], words)

    def test_the_node_firewall_is_shown_and_never_switched(self):
        # the node firewall is always on (owner, 2026-10-21): the Firewalls card shows each node's
        # state and where its admin port answers from; the window has no Enable/Disable, so the
        # fake answers no `firewall set`
        status = self.run_fake("firewall", "status")
        self.assertEqual(status["command"], "firewall status")
        n2 = next(n for n in status["nodes"] if n["node"] == "n2")
        self.assertEqual((n2["node_state"], n2["admin_from"]), ("on", ["198.51.100.7/32"]))
        asked = self.run_fake("firewall", "set", "--node", "n3", "--enabled", "true", "--dry-run")
        self.assertEqual(asked["error"]["kind"], "usage")

    def test_the_health_page_reads_the_check_and_its_triggers_answer_at_once(self):
        check = self.run_fake("check")
        self.assertEqual(check["verdict"], "amber")
        self.assertIn("read via parity",
                      next(r["title"] for r in check["rows"] if r["id"] == "maintenance"))
        self.assertEqual(self.run_fake("repair", "status")["backlog"]["degraded"], 3)
        for words in (("repair", "now"), ("repair", "pause", "--for", "4h"),
                      ("repair", "resume"), ("scrub", "start", "--disk", "7", "--deep"),
                      ("disk", "compact", "3", "--abort")):
            answer = self.run_fake(*words)
            self.assertNotIn("error", answer, words)
            self.assertIsNone(answer["nodes"][0]["error"], words)
        self.assertEqual(self.run_fake("disk", "compact", "5")["error"]["kind"],
                         "needs_confirmation")
        self.assertTrue(self.run_fake("disk", "compact", "5", "--dry-run")["dry_run"])
        started = self.run_fake("disk", "compact", "5", "--yes")
        self.assertTrue(started["result"]["started"])

    def test_the_books_reads_follow_their_flags_and_the_close_plans_before_it_runs(self):
        model = self.run_fake("finance", "costs", "--month", "2026-09", "--model",
                              "--customers", "120")
        self.assertEqual(model["model"]["report"]["break_even"]["customers"], 73)
        self.assertIsNone(self.run_fake("finance", "costs").get("model"))
        read = self.run_fake("finance", "yearend", "--year", "2025")
        self.assertEqual((read["command"], read["year"]), ("finance yearend", 2025))
        self.assertNotIn("action", read, "without --post a read")
        plan = self.run_fake("finance", "yearend", "--post", "--year", "2026", "--dry-run")
        self.assertEqual((plan["action"], plan["dry_run"]), ("finance yearend", True))
        refused = self.run_fake("finance", "yearend", "--post", "--year", "2026")
        self.assertEqual(refused["error"]["kind"], "needs_confirmation")
        out = os.path.join(self.dir, "ebilanz-2026.xml")
        ebilanz = self.run_fake("finance", "ebilanz", "--year", "2026", "--out", out)
        self.assertEqual(ebilanz["files"][0]["path"], out)
        folder = os.path.join(self.dir, "books-2026")
        books = self.run_fake("finance", "export", "--year", "2026", "--out", folder)
        self.assertTrue(all(f["path"].startswith(folder) for f in books["files"]))
        gb = self.run_fake("finance", "jurisdictions", "--code", "gb")
        self.assertEqual((gb["code"], gb["checkout_rate_permille"]), ("GB", 200))
        self.assertIsNone(self.run_fake("finance", "jurisdictions")["code"])
        xml = self.run_fake("finance", "ustva", "2026-09", "--xml", out)
        self.assertEqual(xml["xml_path"], out)
        for words in (["finance", "assets"], ["finance", "ledger"], ["finance", "annual"],
                      ["finance", "zm", "2026-Q3"], ["finance", "deposit", "--out", out]):
            self.assertEqual(self.run_fake(*words)["command"], " ".join(words[:2]))

    def test_a_new_server_waits_for_its_report_and_the_map_changes_plan_before_they_run(self):
        shown = self.run_fake("map", "show")
        self.assertEqual(shown["draft"]["map"]["epoch"], 4)
        plan = self.run_fake("map", "plan")
        self.assertFalse(plan["ok"], "disk 23 has no burn-in record")
        self.assertEqual(plan["gate"][0]["disk"], 23)
        self.assertEqual(self.run_fake("server", "add", "--name", "ams1-s2", "--dc", "ams1")
                         ["error"]["kind"], "needs_confirmation")
        self.assertTrue(self.run_fake("server", "add", "--name", "ams1-s2", "--dc", "ams1",
                                      "--dry-run")["dry_run"])
        added = self.run_fake("server", "add", "--name", "ams1-s2", "--dc", "ams1", "--yes")
        self.assertEqual(added["result"]["server"], 4)
        self.assertIn("AZLINESP", added["result"]["boot"])
        self.assertTrue(self.run_fake("server", "status", "4")["waiting"], "not booted yet")
        reported = self.run_fake("server", "status", "4")
        self.assertFalse(reported["waiting"])
        self.assertEqual({r["level"] for r in reported["check"]}, {"green", "amber", "red"})
        confirmed = self.run_fake("server", "confirm", "4")
        self.assertEqual(len(confirmed["confirmed"]["added"]), 11)
        for words in (["map", "apply"], ["server", "drain", "4"], ["server", "remove", "4"],
                      ["disk", "replace", "ZL2ABC05"]):
            self.assertEqual(self.run_fake(*words)["error"]["kind"], "needs_confirmation", words)
            self.assertTrue(self.run_fake(*words, "--dry-run")["dry_run"], words)
        self.assertEqual(self.run_fake("map", "apply", "--yes")["result"]["epoch"], 4)
        self.assertEqual(self.run_fake("map", "progress")["current"], 2)

    def test_a_burn_in_plans_first_and_runs_only_with_the_serial_typed(self):
        life = self.run_fake("disk", "life")
        self.assertEqual(life["safe_to_remove"],
                         ["ams1-s1: safe to remove: Slot 07, serial ZL2ABC07"])
        self.assertEqual(life["disks"][0]["burnin"]["permille"], 175)
        words = ["disk", "burnin", "ams1-s2", "azlin-data2"]
        self.assertEqual(self.run_fake(*words)["error"]["kind"], "needs_confirmation")
        plan = self.run_fake(*words, "--confirm", "ZL2ABC14", "--dry-run")
        self.assertTrue(plan["dry_run"])
        self.assertTrue(plan["destructive"])
        wrong = self.run_fake(*words, "--confirm", "ZL2ABC15", "--yes")
        self.assertEqual(wrong["error"]["kind"], "refused")
        done = self.run_fake(*words, "--confirm", "ZL2ABC14", "--yes")
        self.assertTrue(done["done"])
        self.assertEqual(done["result"]["label"], "azlin-data2")
        stop = ["disk", "burnin-abort", "ams1-s2", "azlin-data1"]
        self.assertEqual(self.run_fake(*stop)["error"]["kind"], "needs_confirmation")
        self.assertTrue(self.run_fake(*stop, "--dry-run")["dry_run"])

    def test_the_local_storage_answers_its_moves_its_adds_and_an_evacuation_after_a_plan(self):
        moves = self.run_fake("dev", "rebalance")
        self.assertEqual(moves["command"], "dev rebalance")
        self.assertEqual(moves["state"], "rebalancing")
        self.assertEqual([n["name"] for n in moves["nodes"]], ["n1", "n2", "n3"])
        added = self.run_fake("dev", "disk", "add", "--node", "n2")
        self.assertTrue(added["done"])
        self.assertEqual(added["result"]["node"], "n2")
        self.assertEqual(self.run_fake("dev", "node", "add")["action"], "dev node add")
        words = ["dev", "disk", "evacuate", "--node", "n1", "--disk", "azlin-data0"]
        self.assertEqual(self.run_fake(*words)["error"]["kind"], "needs_confirmation")
        plan = self.run_fake(*words, "--dry-run")
        self.assertTrue(plan["dry_run"] and plan["destructive"])
        self.assertTrue(self.run_fake(*words, "--yes")["done"])

    def test_the_map_editors_calls_answer_its_view_a_step_the_preview_and_the_moves(self):
        view = self.run_fake("map", "editor")
        self.assertEqual(view["command"], "map editor")
        self.assertEqual(view["draft_epoch"], 4)
        step = json.dumps({"edit": "set_rule", "rule": {"kind": "three-servers"}},
                          separators=(",", ":"))
        edited = self.run_fake("map", "edit", step)
        self.assertEqual(edited["rule"], {"kind": "three-servers"})
        preview = self.run_fake("map", "preview", "--link-mbps", "8000")
        self.assertEqual(preview["confirm_word"], "eu1")
        self.assertTrue(preview["ok"] and preview["drops"])
        self.assertEqual(self.run_fake("map", "moves")["map_epoch"], 4)
        self.assertTrue(self.run_fake("map", "key", "status")["present"])
        self.assertTrue(self.run_fake("map", "apply", "--yes")["done"])


if __name__ == "__main__":
    unittest.main()
