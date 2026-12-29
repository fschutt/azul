#!/usr/bin/env python3
"""Unit tests for check_tools_list_signed.py."""

import contextlib
import io
import json
import pathlib
import tempfile
import unittest
from unittest import mock

import check_tools_list_signed as mod
import release_check


SAMPLE_LIST = """azlin-tools-list 1
namespace azlin-tools
serial 2026121901
issued 1797686083
tool awk 20261106 wasm32-wasix sha384:aaa -
tool wasix-nasm 3.02 wasm32-wasix sha384:bbb -
module sha384:111 7.6.0 sha384:222 llvm-23.1.8 opts x86_64-unknown-linux-gnu v3 sha384:999
"""
MODULE = ["sha384:111", "7.6.0", "sha384:222", "llvm-23.1.8", "opts", "x86_64-unknown-linux-gnu", "v3"]
ARTIFACT = dict(zip(mod.ARTIFACT_KEY, MODULE), digest="sha384:999")


class CheckToolsListSignedTest(unittest.TestCase):
    def test_index_json_in_sync_ignores_self_rows(self) -> None:
        index = {
            "format": 1,
            "tools": [
                {"name": "awk", "version": "20261106", "target": "wasm32-wasix", "digest": "sha384:aaa"},
                {"name": "wasix-nasm", "version": "3.02", "target": "wasm32-wasix", "digest": "sha384:bbb"},
                {"name": "azci-install", "version": "1", "target": "manifest", "digest": "sha384:ccc"},
                {"name": "azlin-tools-list", "version": "2026121901", "target": "list", "digest": "sha384:ddd"},
            ],
            "tables": {"artifacts": {"rows": [ARTIFACT]}},
        }
        rep = mod.compare_store_and_list(index, SAMPLE_LIST)
        self.assertTrue(rep["ok"], rep)
        self.assertEqual(rep["uploaded_not_signed"], [])
        self.assertEqual(rep["signed_not_in_store"], [])
        self.assertEqual(rep["digest_mismatches"], [])

    def test_a_tool_that_is_left_off_the_list_needs_its_entry(self) -> None:
        tools = [{"name": n, "version": v, "target": "wasm32-wasix", "digest": d} for n, v, d in (("awk", "20261106", "sha384:aaa"), ("wasix-nasm", "3.02", "sha384:bbb"), ("wasix-nasm", "2", "sha384:old"))]
        index = {"tools": tools, "tables": {"artifacts": {"rows": [ARTIFACT]}}}
        gone = {("wasix-nasm", "2", "wasm32-wasix"): {"digest": "sha384:old"}}
        self.assertEqual([r["version"] for r in mod.compare_store_and_list(index, SAMPLE_LIST)["uploaded_not_signed"]], ["2"])
        rep = mod.compare_store_and_list(index, SAMPLE_LIST, gone=gone)
        self.assertEqual((rep["ok"], rep["left_off_the_list"]), (True, ["wasix-nasm 2 wasm32-wasix"]))
        # another file under the same name and version is not the one of the entry
        gone[("wasix-nasm", "2", "wasm32-wasix")]["digest"] = "sha384:other"
        self.assertFalse(mod.compare_store_and_list(index, SAMPLE_LIST, gone=gone)["ok"])

    def test_the_record_of_the_tools_that_are_left_off_says_why_for_each(self) -> None:
        self.assertGreater(len(mod.left_off()), 30)
        entry = {"name": "a", "version": "1", "target": "t", "digest": "sha384:1", "instead": "a 2 t", "reason": "older"}
        with tempfile.TemporaryDirectory() as folder:
            file = pathlib.Path(folder) / "gone.json"
            for bad in ([entry, entry], [{**entry, "reason": " "}], [{**entry, "instead": "a 2"}], [{**entry, "digest": ""}]):
                file.write_text(json.dumps({"gone": bad}))
                with self.assertRaises(ValueError):
                    mod.left_off(file)

    def test_a_signed_text_is_off_the_list_and_a_program_is_not_by_its_name(self) -> None:
        for name, target, off in (
            ("azci-install", "manifest", True), ("azproxy-install", "manifest.sig", True), ("azproxy-install", "x86_64-unknown-linux-musl", False),
            ("azproxy", "server-x86_64-unknown-linux-musl", False), ("azlin-tools-list", "list.sig", True), ("azlin-tools-list", "wasm32-wasix", False),
            ("awk", "manifest", False), ("azci", "x86_64-unknown-linux-musl", False),
        ):
            self.assertEqual(mod.off_the_list(name, target), off, (name, target))

    def test_a_file_of_a_release_is_off_the_list_only_when_it_is_proven(self) -> None:
        good, bad = ({"name": "azproxy", "version": v, "target": "server", "digest": f"sha384:{v}", "size": 1} for v in "12")
        listed = [{"name": "awk", "version": "20261106", "target": "wasm32-wasix", "digest": "sha384:aaa"}, {"name": "wasix-nasm", "version": "3.02", "target": "wasm32-wasix", "digest": "sha384:bbb"}]
        fault_of = lambda row, store: None if row["version"] == "1" else mod.release_files.Fault.NO_MANIFEST
        for rows, ok, left in (([good], True, []), ([good, bad], False, ["2"])):
            index = {"tools": listed + rows, "tables": {"artifacts": {"rows": [ARTIFACT]}}}
            held = {"objects": [{"key": ["tools", r["name"], r["version"], r["target"]], "digest": r["digest"], "size": 1} for r in listed + rows] + [{"key": ["artifacts", *MODULE], "digest": "sha384:999"}]}
            for data in (index, held):
                rep = mod.compare_store_and_list(data, SAMPLE_LIST)
                self.assertFalse(rep["ok"], "a file waits for the check of its manifest")
                mod.settle_release_files(rep, data, fault_of)
                self.assertEqual((rep["ok"], [r["version"] for r in rep["uploaded_not_signed"]], rep["files_of_a_signed_release"]), (ok, left, ["azproxy 1 server"]))

    def test_the_pinned_engines_have_patch_sets(self) -> None:
        sets = mod.pinned_patch_sets()
        self.assertTrue(sets)
        self.assertTrue(all(len(s) == len("sha384:") + 96 for s in sets), sets)
        with mock.patch.object(mod.json, "loads", return_value={"tools": []}), self.assertRaises(ValueError):
            mod.pinned_patch_sets()

    def test_store_held_format_catches_uploaded_not_signed(self) -> None:
        held = {
            "objects": [
                {"key": ["tools", "awk", "20261106", "wasm32-wasix"], "digest": "sha384:aaa"},
                {"key": ["tools", "wasix-nasm", "3.02", "wasm32-wasix"], "digest": "sha384:bbb"},
                {"key": ["tools", "wasix-valkey", "9.2.1", "wasm32-wasix"], "digest": "sha384:eee"},
                {"key": ["artifacts", *MODULE], "digest": "sha384:999"},
            ]
        }
        rep = mod.compare_store_and_list(held, SAMPLE_LIST)
        self.assertFalse(rep["ok"])
        self.assertEqual(
            rep["uploaded_not_signed"],
            [{"name": "wasix-valkey", "version": "9.2.1", "target": "wasm32-wasix", "digest": "sha384:eee"}],
        )

    def test_digest_mismatch_and_signed_missing_fail(self) -> None:
        index = {
            "tools": [
                {"name": "awk", "version": "20261106", "target": "wasm32-wasix", "digest": "sha384:wrong"},
            ],
            "tables": {"artifacts": {"rows": []}},
        }
        rep = mod.compare_store_and_list(index, SAMPLE_LIST)
        self.assertFalse(rep["ok"])
        self.assertEqual(len(rep["digest_mismatches"]), 1)
        self.assertEqual(rep["signed_not_in_store"][0]["name"], "wasix-nasm")
        self.assertEqual(len(rep["artifact_differences"]), 1)

    def test_other_variables_in_the_index_fail(self) -> None:
        index = {
            "tools": [
                {"name": "awk", "version": "20261106", "target": "wasm32-wasix", "digest": "sha384:aaa", "env": '["GH_TOKEN"]'},
                {"name": "wasix-nasm", "version": "3.02", "target": "wasm32-wasix", "digest": "sha384:bbb", "env": None},
            ],
            "tables": {"artifacts": {"rows": [ARTIFACT]}},
        }
        rep = mod.compare_store_and_list(index, SAMPLE_LIST)
        self.assertFalse(rep["ok"])
        self.assertEqual([(r["name"], r["index"], r["list"]) for r in rep["variable_differences"]], [("awk", ["GH_TOKEN"], [])])
        self.assertTrue(mod.compare_store_and_list(index, SAMPLE_LIST.replace("sha384:aaa -", "sha384:aaa GH_TOKEN"))["ok"])

    def test_a_withdrawn_tool_that_is_still_in_the_store_is_no_drift_and_is_said(self) -> None:
        index = {"tools": [{"name": n, "version": v, "target": "wasm32-wasix", "digest": d} for n, v, d in
                           (("awk", "20261106", "sha384:aaa"), ("wasix-nasm", "3.02", "sha384:bbb"), ("go", "1", "sha384:bad"))],
                 "tables": {"artifacts": {"rows": [ARTIFACT]}}}
        self.assertFalse(mod.compare_store_and_list(index, SAMPLE_LIST)["ok"])
        rep = mod.compare_store_and_list(index, SAMPLE_LIST, withdrawn={"sha384:bad"})
        self.assertTrue(rep["ok"])
        self.assertEqual(rep["withdrawn_in_store"], ["go 1 wasm32-wasix"])

    def test_allow_missing_release_rows_only_for_store_held(self) -> None:
        lst = SAMPLE_LIST + "tool azci 1 x86_64-unknown-linux-musl sha384:fff -\n"
        held = {
            "objects": [
                {"key": ["tools", "awk", "20261106", "wasm32-wasix"], "digest": "sha384:aaa"},
                {"key": ["tools", "wasix-nasm", "3.02", "wasm32-wasix"], "digest": "sha384:bbb"},
                {"key": ["artifacts", *MODULE], "digest": "sha384:999"},
            ]
        }
        self.assertFalse(mod.compare_store_and_list(held, lst)["ok"])
        self.assertTrue(mod.compare_store_and_list(held, lst, allow_missing_release_rows=True)["ok"])

    def test_an_artifact_with_another_digest_fails_when_the_count_is_equal(self) -> None:
        held = {
            "objects": [
                {"key": ["tools", "awk", "20261106", "wasm32-wasix"], "digest": "sha384:aaa"},
                {"key": ["tools", "wasix-nasm", "3.02", "wasm32-wasix"], "digest": "sha384:bbb"},
                {"key": ["artifacts", *MODULE], "digest": "sha384:swapped"},
            ]
        }
        rep = mod.compare_store_and_list(held, SAMPLE_LIST)
        self.assertFalse(rep["ok"])
        self.assertEqual(rep["artifact_differences"], [{"key": MODULE, "index_digest": "sha384:swapped", "list_digest": "sha384:999"}])

    def test_a_module_of_an_engine_that_is_not_pinned_may_be_off_the_list(self) -> None:
        held = {
            "objects": [
                {"key": ["tools", "awk", "20261106", "wasm32-wasix"], "digest": "sha384:aaa"},
                {"key": ["tools", "wasix-nasm", "3.02", "wasm32-wasix"], "digest": "sha384:bbb"},
                {"key": ["artifacts", *MODULE], "digest": "sha384:999"},
            ]
        }
        without = "".join(line for line in SAMPLE_LIST.splitlines(keepends=True) if not line.startswith("module "))
        rep = mod.compare_store_and_list(held, without, patch_sets={"sha384:new"})
        self.assertTrue(rep["ok"], rep)
        self.assertEqual(rep["retired_artifacts_in_store"], 1)
        self.assertFalse(mod.compare_store_and_list(held, without, patch_sets={"sha384:222"})["ok"], "the module of the pinned engine is missing")
        self.assertFalse(mod.compare_store_and_list(held, without)["ok"])
        # one that is on the list has to be in the store with the same bytes, whatever engine it is for
        held["objects"][2]["digest"] = "sha384:swapped"
        self.assertFalse(mod.compare_store_and_list(held, SAMPLE_LIST, patch_sets={"sha384:new"})["ok"])
        del held["objects"][2]
        self.assertFalse(mod.compare_store_and_list(held, SAMPLE_LIST, patch_sets={"sha384:new"})["ok"])

    def test_a_list_without_a_good_signature_fails(self) -> None:
        held = {
            "objects": [
                {"key": ["tools", "awk", "20261106", "wasm32-wasix"], "digest": "sha384:aaa"},
                {"key": ["tools", "wasix-nasm", "3.02", "wasm32-wasix"], "digest": "sha384:bbb"},
                {"key": ["artifacts", *MODULE], "digest": "sha384:999"},
            ]
        }
        with tempfile.TemporaryDirectory() as folder:
            base = pathlib.Path(folder)
            (base / "held.json").write_text(json.dumps(held))
            (base / "list").write_text(SAMPLE_LIST)
            (base / "list.sig").write_bytes(b"signature")
            args = ["--index", str(base / "held.json"), "--list", str(base / "list")]

            def verify(key, text, signature):
                if (key, text, signature) != ("key", SAMPLE_LIST.encode(), b"signature"):
                    raise release_check.Refused("the signature is not good")

            with mock.patch.object(release_check, "release_key", return_value="key"), mock.patch.object(release_check, "verify", side_effect=verify):
                with contextlib.redirect_stdout(io.StringIO()) as said:
                    self.assertEqual(mod.main(args), 0)
                    (base / "list").write_text(SAMPLE_LIST.replace("issued 1797686083", "issued 1797686084"))
                    self.assertEqual(mod.main(args), 1)
                self.assertIn("SIGNATURE: the signature is not good", said.getvalue())

    def test_only_the_release_key_counts(self) -> None:
        with self.assertRaises(release_check.Refused):
            release_check.checked_key("ab" * 2624)
        with self.assertRaises(release_check.Refused):
            release_check.checked_key("ab")
        key = "ab" * 2624
        self.assertEqual(release_check.checked_key(key + "\n", want=release_check.key_id(key)), key)

    def test_a_signature_does_not_make_a_test_build_right(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            base = pathlib.Path(folder)
            (base / "program").write_bytes(b"\x7fELF" + b"x" * 100)
            (base / "sig").write_bytes(b"signature")
            with mock.patch.object(release_check, "verify") as verify:
                release_check.signed_file("key", base / "program", base / "sig")
                verify.assert_called_once_with("key", (base / "program").read_bytes(), b"signature")
                (base / "program").write_bytes(b"\x7fELF" + b"x" * 100 + b"AZLIN-BUILD-MARKER:trial:why")
                with self.assertRaisesRegex(release_check.Refused, "is a test build .*trial"):
                    release_check.signed_file("key", base / "program", base / "sig")

    def test_a_check_program_that_lies_here_has_to_be_the_pinned_one(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            other = pathlib.Path(folder) / "other"
            other.write_text("#!/bin/sh\nexit 0\n")
            with mock.patch.dict("os.environ", {"AZLIN_VERIFY": str(other)}), mock.patch.object(release_check, "fetch", side_effect=AssertionError("nothing is downloaded")):
                with mock.patch("platform.system", return_value="Linux"), mock.patch("platform.machine", return_value="x86_64"), self.assertRaises(release_check.Refused):
                    release_check.check_tool(folder)


if __name__ == "__main__":
    unittest.main()
