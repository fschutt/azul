#!/usr/bin/env python3
"""Tests of the pure parts of wp_b_android_open_proof.py (no device)."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import wp_b_android_open_proof as proof  # noqa: E402

THREADTIME = "12-03 00:10:11.123  1234  1250 I RustStdoutStderr: "


class PureParts(unittest.TestCase):
    def test_the_app_is_the_first_part_of_the_apks_name(self):
        self.assertEqual(proof.app_of("demo-out/apps/AzNotes-e2e-android-x86_64.apk"), "AzNotes")
        self.assertEqual(proof.app_of("AzContacts-e2e-android-arm64.apk"), "AzContacts")

    def test_the_open_request_lines_are_read_as_numbers_in_the_order_they_came(self):
        log = "\n".join([
            "12-03 00:10:10.000  1234  1234 I other: not ours",
            THREADTIME + "AZNOTES_OPEN_REQUEST files 1 texts 0 failed 0 launched 0",
            THREADTIME + "AZNOTES_OPEN_REQUEST files 2 texts 1 failed 1 launched 1",
        ])
        self.assertEqual(
            proof.request_lines(log, "AZNOTES_OPEN_REQUEST"),
            [{"files": 1, "texts": 0, "failed": 0, "launched": 0}, {"files": 2, "texts": 1, "failed": 1, "launched": 1}],
        )
        self.assertEqual(proof.request_lines(log, "AZCONTACTS_OPEN_REQUEST"), [])

    def test_the_contacts_line_has_no_texts_and_is_read_all_the_same(self):
        log = THREADTIME + "AZCONTACTS_OPEN_REQUEST files 1 failed 0 launched 1"
        self.assertEqual(proof.request_lines(log, "AZCONTACTS_OPEN_REQUEST"), [{"files": 1, "failed": 0, "launched": 1}])

    def test_the_names_of_the_files_that_became_pages_keep_their_spaces(self):
        log = "\n".join([
            THREADTIME + "AZNOTES_ARRIVED 3f2a9c hello.md",
            THREADTIME + "AZNOTES_ARRIVED 77be01 Trip plan.md",
            THREADTIME + "AZNOTES_OPEN 77be01",
        ])
        self.assertEqual(proof.arrived_names(log, "AZNOTES_ARRIVED"), ["hello.md", "Trip plan.md"])

    def test_every_app_with_a_case_names_a_marker_and_a_cold_step(self):
        for app, case in proof.CASES.items():
            self.assertTrue(case["marker"].startswith(app.upper()), app)
            self.assertTrue(case["steps"], app)
            self.assertTrue(case["cold"][0].endswith("-cold"), app)

    def test_the_types_sent_are_the_ones_the_manifest_declares(self):
        try:
            import tomllib
        except ModuleNotFoundError:  # Python 3.10: the package the other scripts of the repository take
            tomllib = __import__("tomli")
        toml = tomllib.loads((Path(__file__).resolve().parents[1] / "demo_apps.toml").read_text(encoding="utf-8"))
        declared = {a["package"]: {m for d in a.get("documents", []) for m in d.get("mime", [])} for a in toml["app"]}
        for app, case in proof.CASES.items():
            for _name, _action, _doc, mime, _arrived in case["steps"] + [case["cold"]]:
                self.assertIn(mime, declared[app], f"{app} must declare {mime}: the system offers it for nothing else")


if __name__ == "__main__":
    unittest.main()
