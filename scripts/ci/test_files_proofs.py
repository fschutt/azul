#!/usr/bin/env python3
"""Tests of the pure parts of scripts/ci/android_files_proof.py and scripts/ci/ios_files_proof.py (python3 -I scripts/ci/test_files_proofs.py):
the bytes the self-test's rows write are the SAME bytes the proofs compute (the constants are the ones the Rust test pins:
examples/azul-selftest/src/probes/files_test.rs), and the lines the apps log are read the way they are written."""
import json
import plistlib
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import android_files_proof as android  # noqa: E402
import ios_files_proof as ios  # noqa: E402


def fnv1a64(data):
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return h


class BytesTests(unittest.TestCase):
    def test_the_files_of_the_rows_are_the_bytes_the_rust_test_pins(self):
        one = android.share_one_bytes()
        self.assertEqual((len(one), fnv1a64(one)), (1047, 0x9CBE42B1DF16258D))
        a, b = android.share_many_bytes("a"), android.share_many_bytes("b")
        self.assertEqual((len(a), fnv1a64(a)), (68, 0x662833021BBB1B4D))
        self.assertEqual((len(b), fnv1a64(b)), (74, 0xD66126D07FC5DB05))

    def test_the_digest_is_fnv_1a(self):
        self.assertEqual(fnv1a64(b""), 0xCBF29CE484222325)
        self.assertEqual(fnv1a64(b"a"), 0xAF63DC4C8601EC8C)
        self.assertEqual(fnv1a64(b"foobar"), 0x85944171F73967E8)


class LogTests(unittest.TestCase):
    def test_the_receivers_lines_are_read_in_order_and_a_broken_one_is_kept_as_such(self):
        log = ("11-28 10:00:00.1  1  2 I AzShareLab: AZ_SHARELAB_RECEIVED {\"action\":\"SEND\",\"items\":[]}\n"
               "11-28 10:00:01.1  1  2 I Other: nothing\n"
               "11-28 10:00:02.1  1  2 I AzShareLab: AZ_SHARELAB_RECEIVED {broken\n")
        got = android.received_lines(log)
        self.assertEqual(got[0], {"action": "SEND", "items": []})
        self.assertIn("unparsable", got[1])
        self.assertEqual(android.received_lines(""), [])

    def test_the_open_handlers_lines_and_the_report_row_are_found(self):
        console = ('noise\nAZ_SELFTEST_OPEN {"action":"View","launched_app":true,"skipped":0,"items":[{"kind":"Url","text":"azselftest://x"}]}\n'
                   'AZ_SELFTEST_REPORT {"app":"AzSelfTest","rows":[{"id":"files.share_one","verdict":"PASS","detail":"the system\'s sheet for one file was shown"}]}\n'
                   'AZ_SELFTEST_REPORT_PART 1/2 {"not":"this"}\n')
        lines = ios.open_lines(console)
        self.assertEqual(len(lines), 1)
        self.assertTrue(lines[0]["launched_app"])
        row = ios.report_row(console, "files.share_one")
        self.assertEqual(row["verdict"], "PASS")
        self.assertIsNone(ios.report_row(console, "files.nothing"))
        self.assertIsNone(ios.report_row("", "files.share_one"))


class OpenInTests(unittest.TestCase):
    def test_the_digest_of_a_working_copy_is_the_one_the_app_logs(self):
        # the app logs `"fnv":"0x..."` with Rust's {:#x}: lower case hex without padding
        self.assertEqual(hex(android.fnv1a64(b"")), "0xcbf29ce484222325")
        self.assertEqual(hex(android.fnv1a64(android.HELLO)), hex(fnv1a64(android.HELLO)))
        self.assertEqual(android.BIG_BYTES, 3 * 1024 * 1024)

    def test_the_open_handlers_and_the_rows_lines_are_read_from_a_logcat(self):
        log = ('11-28 10:00:00.1 1 2 I RustStdoutStderr: AZ_SELFTEST_OPEN {"action":"View","launched_app":false,"items":[{"name":"hello.md","len":45}]}\n'
               '11-28 10:00:01.1 1 2 I RustStdoutStderr: AZ_SELFTEST_ROW {"id":"files.write_back","verdict":"PASS","detail":"saved","ms":1200}\n'
               '11-28 10:00:02.1 1 2 I RustStdoutStderr: AZ_SELFTEST_OPEN {broken\n')
        opened = android.open_lines(log)
        self.assertEqual(opened[0]["items"][0]["name"], "hello.md")
        self.assertIn("unparsable", opened[1])
        rows = android.row_lines(log)
        self.assertEqual([(r["id"], r["verdict"]) for r in rows], [("files.write_back", "PASS")])


class PlistTests(unittest.TestCase):
    def test_the_declarations_of_a_built_app_are_read_from_its_info_plist(self):
        with tempfile.TemporaryDirectory() as d:
            info = {
                "CFBundleDocumentTypes": [{"CFBundleTypeName": "Markdown document"}, {"CFBundleTypeName": "Any file"}],
                "CFBundleURLTypes": [{"CFBundleURLSchemes": ["azselftest"]}],
                "LSSupportsOpeningDocumentsInPlace": True,
            }
            (Path(d) / "Info.plist").write_bytes(plistlib.dumps(info))
            names, schemes, in_place = ios.declarations(d)
            self.assertEqual(names, {"Markdown document", "Any file"})
            self.assertEqual(schemes, {"azselftest"})
            self.assertTrue(in_place)
            self.assertEqual(ios.declarations(Path(d) / "missing"), (set(), set(), False))


class LinkStepTests(unittest.TestCase):
    """The links step of the iOS proof: the Simulator's own alert needs a tap, so without idb the links are not sent at all."""

    def proof(self, directory):
        return ios.Proof("UDID", "com.azul.AzSelfTest", Path(directory) / "AzSelfTest.app", directory)

    def test_without_idb_no_link_is_sent_and_the_step_says_why(self):
        sent = []
        with tempfile.TemporaryDirectory() as d, mock.patch.object(ios.shutil, "which", return_value=None), \
                mock.patch.object(ios.sim, "sh", side_effect=lambda argv, **kw: sent.append(argv) or (0, "")):
            proof = self.proof(d)
            proof.link_step()
            self.assertEqual(sent, [])  # not even a launch: nothing was asked of the Simulator
            self.assertTrue(proof.ok)  # a limit of the Simulator is information, not a failure
            self.assertTrue(any("[info]" in line and "Open in" in line for line in proof.lines))
            self.assertFalse(proof.idb_tap("Open"))

    def test_idb_taps_the_centre_of_the_element_with_the_label_and_nothing_else(self):
        screen = json.dumps([
            {"AXLabel": "Cancel", "frame": {"x": 40, "y": 700, "width": 100, "height": 50}},
            {"AXLabel": "Open", "frame": {"x": 160, "y": 700, "width": 100, "height": 50}},
        ])
        taps = []

        def fake_run(argv, **kw):
            return mock.Mock(stdout=screen, stderr="", returncode=0)

        def fake_sh(argv, **kw):
            taps.append(argv)
            return 0, ""

        with tempfile.TemporaryDirectory() as d, mock.patch.object(ios.shutil, "which", return_value="/usr/bin/idb"), \
                mock.patch.object(ios.subprocess, "run", side_effect=fake_run), mock.patch.object(ios.sim, "sh", side_effect=fake_sh):
            proof = self.proof(d)
            self.assertTrue(proof.idb_tap("Open", seconds=2))
            self.assertEqual(taps, [["idb", "ui", "tap", "--udid", "UDID", "210", "725"]])
            taps.clear()
            self.assertFalse(proof.idb_tap("Delete", seconds=1.2))  # no such element: nothing is tapped
            self.assertEqual(taps, [])


if __name__ == "__main__":
    unittest.main()
