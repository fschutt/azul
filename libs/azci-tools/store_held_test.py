#!/usr/bin/env python3
"""Unit tests for store_held.py."""

import json
import unittest

import store_held as mod

HEAD = "azlin-tools-list 1\nnamespace azlin-tools\nserial 1\nissued 1\n"
OLD = HEAD + "tool awk 1 wasm32-wasix sha384:aaa -\n"
NEW = OLD + "tool dash 2 wasm32-wasix sha384:bbb -\n"
INGEST = json.dumps({"tools": [{"name": "dash", "version": "2", "ok": True, "sha256": "ff"}, {"name": "bad", "version": "1", "ok": False}]}).encode()


def row(name, version, digest):
    return {"key": ["tools", name, version, "wasm32-wasix"], "digest": digest, "size": 10, "stored": 5, "encoding": "zstd"}


def added(name="dash", version="2", digest="sha384:bbb", commit="c" * 40):
    return mod.add({"format": 1, "objects": []}, {"objects": [row(name, version, digest)]}, INGEST, "SH4", "vps2", commit)


class StoreHeldTest(unittest.TestCase):
    def test_a_row_keeps_its_build_and_proves_the_list(self):
        held = added()
        self.assertEqual(held["objects"][0]["build"]["job"], "SH4")
        self.assertEqual(held["objects"][0]["build"]["file_sha256"], "ff")
        self.assertEqual((held["plain_bytes"], held["stored_bytes"]), (10, 5))
        self.assertEqual(mod.untraced(NEW, OLD, held), [])

    def test_a_tool_known_from_the_index_only_is_refused(self):
        self.assertIn("index of the store only", mod.untraced(NEW, OLD, {"objects": []})[0])
        self.assertIn("which build", mod.untraced(NEW, OLD, {"objects": [row("dash", "2", "sha384:bbb")]})[0])
        self.assertIn("store-held.json has", mod.untraced(NEW, OLD, added(digest="sha384:ccc"))[0])

    def test_a_withdrawn_tool_never_comes_back(self):
        denied = {"sha384:bbb": "failing tests pass"}
        self.assertIn("withdrawn", mod.untraced(NEW, OLD, added(), denied)[0])
        self.assertIn("withdrawn", mod.untraced(NEW, NEW, added(), denied)[0])
        said = OLD + "tool dash 2 withdrawn/wasm32-wasix/failing-tests-pass sha384:bbb -\n"
        self.assertEqual(mod.untraced(said, OLD, {"objects": []}, denied), [])
        self.assertIn("sha384:eafddf55", " ".join(mod.withdrawn_digests()))

    def test_a_signed_tool_whose_digest_changed_needs_a_build_too(self):
        self.assertEqual(len(mod.untraced(OLD.replace("aaa", "eee"), OLD, {"objects": []})), 1)

    def test_a_tool_that_did_not_pass_or_a_bad_commit_is_refused(self):
        for bad in ({"name": "bad", "version": "1"}, {"name": "other"}, {"commit": "abc"}):
            with self.assertRaises(ValueError):
                added(**bad)


if __name__ == "__main__":
    unittest.main()
