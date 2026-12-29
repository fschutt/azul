#!/usr/bin/env python3
"""The gate that keeps some crates to one program: what it finds, what it leaves alone, and that the lock file of the tree is green."""
import importlib.util
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("linked_crates_gate", ROOT / "scripts/ci/linked_crates_gate.py")
gate = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(gate)

RULES = [("the client", ("client", "proto*"), {"client", "window"})]


def lock(*rows):
    """Each row: name, version, where it comes from ('' for ours), the names it depends on."""
    text = "version = 4\n"
    for name, version, source, depends in rows:
        text += f'\n[[package]]\nname = "{name}"\nversion = "{version}"\n'
        text += f'source = "{source}"\n' if source else ""
        text += "dependencies = [\n" + "".join(f' "{one}",\n' for one in depends) + "]\n" if depends else ""
    return text


INDEX = "registry+https://github.com/rust-lang/crates.io-index"
GIT = "git+https://example.org/x?rev=1"
BASE = [
    ("client", "0.1.0", "", ["proto-core"]),
    ("proto-core", "1.0.0", INDEX, ["bytes"]),
    ("bytes", "1.0.0", INDEX, []),
    ("shared", "0.1.0", "", ["bytes"]),
    ("window", "0.1.0", "", ["client", "shared"]),
]


class LinkedCrates(unittest.TestCase):
    def test_the_program_that_may_have_it_is_left_alone(self):
        self.assertEqual(gate.faults(lock(*BASE, ("server", "0.1.0", "", ["shared"])), RULES), [])

    def test_another_program_is_named_with_the_way(self):
        found = gate.faults(lock(*BASE, ("server", "0.1.0", "", ["middle"]), ("middle", "2.0.0", INDEX, ["proto-core"])), RULES)
        self.assertEqual(found, ["server reaches proto-core (the client): server -> middle -> proto-core"])

    def test_a_shared_crate_of_ours_is_found_too(self):
        rows = [row if row[0] != "shared" else ("shared", "0.1.0", "", ["client"]) for row in BASE]
        self.assertEqual(gate.faults(lock(*rows), RULES), ["shared reaches client (the client): shared -> client"])

    def test_two_versions_and_two_sources_of_one_crate_are_told_apart(self):
        rows = [
            *BASE,
            ("twice", "1.0.0", INDEX, []),
            ("twice", "2.0.0", INDEX, ["proto-core"]),
            ("fork", "1.0.0", INDEX, []),
            ("fork", "1.0.0", GIT + "#abc", ["proto-core"]),
            ("good", "0.1.0", "", ["twice 1.0.0", f"fork 1.0.0 ({INDEX})"]),
            ("bad", "0.1.0", "", ["twice 2.0.0"]),
            ("worse", "0.1.0", "", [f"fork 1.0.0 ({GIT})"]),
        ]
        self.assertEqual([line.split(" (")[0] for line in gate.faults(lock(*rows), RULES)], ["bad reaches proto-core", "worse reaches proto-core"])

    def test_a_rule_whose_crates_are_gone_is_said(self):
        self.assertIn("none of its crates", gate.faults(lock(("server", "0.1.0", "", [])), RULES)[0])

    def test_the_tree_is_green(self):
        self.assertEqual(gate.faults((ROOT / "Cargo.lock").read_text(encoding="utf-8")), [])


if __name__ == "__main__":
    unittest.main()
