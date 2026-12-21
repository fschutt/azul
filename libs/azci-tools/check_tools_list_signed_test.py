#!/usr/bin/env python3
"""Unit tests for check_tools_list_signed.py."""

import unittest

import check_tools_list_signed as mod


SAMPLE_LIST = """azlin-tools-list 1
namespace azlin-tools
serial 2026121901
issued 1797686083
tool awk 20261106 wasm32-wasix sha384:aaa -
tool wasix-nasm 3.02 wasm32-wasix sha384:bbb -
artifact sha384:111 7.6.0 sha384:222 llvm-23.1.8 opts x86_64-unknown-linux-gnu v3
"""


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
            "tables": {"artifacts": {"rows": [{"digest": "sha384:111"}]}},
        }
        rep = mod.compare_store_and_list(index, SAMPLE_LIST)
        self.assertTrue(rep["ok"], rep)
        self.assertEqual(rep["uploaded_not_signed"], [])
        self.assertEqual(rep["signed_not_in_store"], [])
        self.assertEqual(rep["digest_mismatches"], [])

    def test_store_held_format_catches_uploaded_not_signed(self) -> None:
        held = {
            "objects": [
                {"key": ["tools", "awk", "20261106", "wasm32-wasix"], "digest": "sha384:aaa"},
                {"key": ["tools", "wasix-nasm", "3.02", "wasm32-wasix"], "digest": "sha384:bbb"},
                {"key": ["tools", "wasix-valkey", "9.2.1", "wasm32-wasix"], "digest": "sha384:eee"},
                {"key": ["artifacts", "sha384:111"], "digest": "sha384:111"},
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
        self.assertTrue(rep["artifact_count_mismatch"])

    def test_allow_missing_release_rows_only_for_store_held(self) -> None:
        lst = SAMPLE_LIST + "tool azci 1 x86_64-unknown-linux-musl sha384:fff -\n"
        held = {
            "objects": [
                {"key": ["tools", "awk", "20261106", "wasm32-wasix"], "digest": "sha384:aaa"},
                {"key": ["tools", "wasix-nasm", "3.02", "wasm32-wasix"], "digest": "sha384:bbb"},
                {"key": ["artifacts", "sha384:111"], "digest": "sha384:111"},
            ]
        }
        self.assertFalse(mod.compare_store_and_list(held, lst)["ok"])
        self.assertTrue(mod.compare_store_and_list(held, lst, allow_missing_release_rows=True)["ok"])


if __name__ == "__main__":
    unittest.main()
