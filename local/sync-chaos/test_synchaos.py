#!/usr/bin/env python3
"""Tests of the sync chaos harness itself: python3 local/sync-chaos/test_synchaos.py

The scenarios prove the sync rules; these prove the scenarios hang together: every file loads,
every rule a scenario names is a rule of the plan and every rule of the plan has a scenario,
every mutant is caught by some scenario, every catalogue id is covered, and the name policy
refuses what it must."""

import os
import re
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

from synchaos import names  # noqa: E402
from synchaos.refsync import IGNORE_FILE, MUTANTS, Rules, link_target_safe  # noqa: E402
from synchaos.scenario import load_all  # noqa: E402

PLAN = os.environ.get("SYNCCHAOS_PLAN", os.path.join(HERE, "..", "..", "planning", "tables.md"))
# The sync rules are the tables of section 6.10 of the architecture, kept in planning/tables.md as one block per table
# under a "### 6.10 table: ..." heading, each running to the next heading. The other tables have their own ids (build
# units S1..., decisions D1...) that are not rules.
PLAN_SECTION = "### 6.10 table: "


def plan_text():
    with open(PLAN, encoding="utf-8") as f:
        text = f.read()
    blocks = re.findall(r"^" + re.escape(PLAN_SECTION) + r".*?(?=^#{1,3} |\Z)", text, re.M | re.S)
    if not blocks:
        raise AssertionError(f"no {PLAN_SECTION!r} heading in {PLAN}")
    return "".join(blocks)
CATALOGUE = os.environ.get(
    "SYNCCHAOS_CATALOGUE", os.path.join(HERE, "..", "..", "planning", "research", "sync-bugs", "catalogue.toml")
)


class Scenarios(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.scenarios = load_all(os.path.join(HERE, "scenarios"))

    def test_every_scenario_file_loads_and_at_least_forty_come_from_first_principles(self):
        self.assertGreaterEqual(len(self.scenarios), 40)

    def test_every_rule_a_scenario_names_is_in_the_plan_and_every_rule_has_a_scenario(self):
        plan_rules = set(re.findall(r"^\| ([ACDEIMOPSV]\d+) \|", plan_text(), re.M))
        named = {r for s in self.scenarios for r in s.rules}
        self.assertEqual(sorted(named - plan_rules), [], "rules no table of the plan defines")
        self.assertEqual(sorted(plan_rules - named), [], "rules of the plan no scenario proves")

    def test_every_mutant_is_caught_by_some_scenario(self):
        caught = {m for s in self.scenarios for combo in s.catches for m in combo.split("+")}
        self.assertEqual(sorted(set(MUTANTS) - caught), [])

    def test_a_vm_or_dc_scenario_names_its_command_and_a_pending_one_its_reason(self):
        for s in self.scenarios:
            if s.mode != "host":
                self.assertTrue(s.linux_round, s.id)
            if s.status == "pending":
                self.assertTrue(s.pending, s.id)

    def test_every_catalogue_entry_is_covered_when_the_catalogue_is_here(self):
        if not os.path.exists(CATALOGUE):
            self.skipTest(f"no catalogue at {CATALOGUE} (SYNCCHAOS_CATALOGUE)")
        import tomllib
        with open(CATALOGUE, "rb") as f:
            ids = {b["id"] for b in tomllib.load(f)["bug"]}
        named = {i for s in self.scenarios for i in s.sources}
        self.assertEqual(sorted(ids - named), [], "uncovered")
        self.assertEqual(sorted(named - ids), [], "unknown")


class NamePolicy(unittest.TestCase):
    def test_names_that_climb_out_or_carry_controls_are_refused_everywhere(self):
        for key in ["../x", "a/../../x", "/etc/x", "\\\\server\\x", "C:\\x", "C:x", "a\\b", "a\0b", "bell\x07",
                    "del\x7f", "nel\x85", "a\udcc0\udcafb", "non\ufdd0char", "x\uffff", "", "a//b", "a/./b", "a/", ".azsync/x",
                    ".azlin/cache", "ä" * 128]:
            self.assertIsNotNone(names.key_problem(key), repr(key))

    def test_ordinary_names_pass_including_emoji_and_long_but_valid_ones(self):
        for key in ["notes.txt", "a/b/c.txt", "smile\U0001F600.txt", "ä" * 127, "x" * 255, "dir/C:inner.txt", "report.txt:hidden"]:
            self.assertIsNone(names.key_problem(key), repr(key))

    def test_windows_refuses_reserved_names_streams_trailing_dots_and_its_characters(self):
        for key in ["CON.txt", "aux", "nul.tar.gz", "COM\u00b9.txt", "trailing.", "space ", "note:1.txt", "dir/C:inner.txt",
                    "report.txt:hidden", "why?.txt", "<x>", "pipe|"]:
            self.assertIsNotNone(names.windows_problem(key), key)
        self.assertIsNone(names.windows_problem("console.txt"))

    def test_the_fold_joins_case_and_normalization_only_where_the_disk_does(self):
        nfc, nfd = "caf\u00e9", "cafe\u0301"
        self.assertEqual(names.fold(nfc, True, True), names.fold(nfd.upper(), True, True))
        self.assertNotEqual(names.fold(nfc, False, False), names.fold(nfd, False, False))

    def test_names_that_lie_to_the_eye_are_flagged_and_escaped(self):
        for key in ["invoice\u202efdp.exe", "pay\u200bpal.pdf", "p\u0430ypal.pdf", "statement\u2024pdf"]:
            self.assertTrue(names.display_risks(key), key)
        self.assertEqual(names.display_risks("plain.pdf"), [])
        self.assertEqual(names.escaped("invoice\u202efdp.exe"), "invoice<U+202E>fdp.exe")

    def test_a_link_may_only_point_inside_the_root(self):
        self.assertTrue(link_target_safe("docs-alias", "docs"))
        self.assertTrue(link_target_safe("a/b/link", "../c"))
        for target in ["../x", "/etc", "a/../../x", "C:\\x", ".azlin/sync"]:
            self.assertFalse(link_target_safe("link", target), target)



class IgnoreRules(unittest.TestCase):
    """The reference reads the folder's ignore file as the engine does (azcloud-kit rules.rs)."""

    def test_the_ignore_file_is_the_engines(self):
        self.assertEqual(IGNORE_FILE, ".azcloudignore")

    def test_a_negated_line_takes_back_what_came_before_it(self):
        rules = Rules(["node_modules/", "!keep/node_modules/"])
        self.assertTrue(rules.excluded("node_modules/x.js", False))
        self.assertTrue(rules.excluded("app/node_modules/x.js", False))
        self.assertFalse(rules.excluded("keep/node_modules/y.js", False))
        self.assertTrue(Rules(["build/", "!build/keep.txt"]).excluded("build/keep.txt", False),
                        "a file inside an excluded folder stays excluded")
        self.assertTrue(Rules(["\\!x.txt"]).excluded("!x.txt", False))
        self.assertFalse(Rules(["\\!x.txt"]).excluded("x.txt", False))

    def test_a_linux_volume_trash_and_lost_and_found_are_never_synced(self):
        rules = Rules([])
        self.assertTrue(rules.excluded(".Trash-1000/files/old.txt", False))
        self.assertTrue(rules.excluded("lost+found/#123", False))
        self.assertFalse(rules.excluded("lost+found", False))


if __name__ == "__main__":
    unittest.main()
