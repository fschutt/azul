#!/usr/bin/env python3
"""Unit tests for store_held.py."""

import contextlib
import io
import json
import pathlib
import tempfile
import unittest
from unittest import mock

import store_held as mod

HEAD = "azlin-tools-list 1\nnamespace azlin-tools\nserial 1\nissued 1\n"
OLD = HEAD + "tool awk 1 wasm32-wasix sha384:aaa -\n"
NEW = OLD + "tool dash 2 wasm32-wasix sha384:bbb -\n"
INGEST = json.dumps({"tools": [{"name": "dash", "version": "2", "ok": True, "sha256": "ff", "size": 10}, {"name": "bad", "version": "1", "ok": False}]}).encode()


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

    def test_a_tool_may_ask_for_the_variables_of_tools_json_only(self):
        asks = OLD.replace("sha384:aaa -", "sha384:aaa AWK_TOKEN,GH_TOKEN")
        self.assertIn("AWK_TOKEN", mod.untraced(asks, asks, {"objects": []})[0])
        self.assertIn("GH_TOKEN", mod.untraced(asks, asks, {"objects": []}, None, {"awk": {"AWK_TOKEN"}})[0])
        self.assertEqual(mod.untraced(asks, asks, {"objects": []}, None, {"awk": {"AWK_TOKEN", "GH_TOKEN"}}), [])
        self.assertEqual(mod.declared_variables()["cargo"], {"CARGO_REGISTRY_TOKEN"})

    def test_a_second_line_for_one_tool_or_module_is_an_error(self):
        for again in ("tool awk 1 wasm32-wasix sha384:eee -\n", "module a b c d e f g sha384:1\nmodule a b c d e f g sha384:2\n"):
            with self.assertRaises(ValueError):
                mod.untraced(OLD + again, OLD, {"objects": []})

    def test_every_tool_that_is_new_since_19_december_has_its_build(self):
        lists = sorted((mod.HERE / "tools-list").glob("tools-list-??????????"))
        held = json.loads((mod.HERE / "store-held.json").read_text())
        first = lists[0].read_text()
        self.assertEqual(lists[0].name, "tools-list-2026121901")
        for file in lists[1:]:
            text = file.read_text()
            gone = {"go 1.25.8", "wasix-bash 1.0.25"}  # withdrawn after the list that still names them
            left = [p for p in mod.untraced(text, first, held, mod.withdrawn_digests(), mod.declared_variables()) if not any(p.startswith(g) for g in gone)]
            self.assertEqual(left, [], file.name)

    def test_only_a_signed_list_counts_as_the_previous_one(self):
        with tempfile.TemporaryDirectory() as folder:
            text, previous = pathlib.Path(folder) / "new", pathlib.Path(folder) / "old"
            text.write_text(HEAD)
            previous.write_text(HEAD)
            pathlib.Path(f"{previous}.sig").write_text("s")
            def prove(verify):
                with mock.patch.object(mod.release_check, "release_key", return_value="ab"), mock.patch.object(mod.release_check, "verify", verify), mock.patch.object(mod.lists, "left_off", return_value={}), contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(io.StringIO()):
                    return mod.main(["prove", str(text), "--previous", str(previous)])
            self.assertEqual(prove(lambda *a: None), 0)
            def refuse(*a):
                raise mod.release_check.Refused("no")
            self.assertEqual(prove(refuse), 1)
            pathlib.Path(f"{previous}.sig").unlink()
            self.assertEqual(prove(lambda *a: None), 2)

    def test_a_line_of_the_last_list_goes_only_with_a_reason(self):
        gone = {("awk", "1", "wasm32-wasix"): {"digest": "sha384:aaa", "instead": "awk 2 wasm32-wasix-e83", "reason": "older"}}
        now = HEAD + "tool awk 2 wasm32-wasix-e83 sha384:bbb -\n"
        self.assertEqual(mod.lost(now, OLD, gone, {}), [])
        self.assertIn("does not name it", mod.lost(now, OLD, {}, {})[0])
        self.assertEqual(mod.lost(now, OLD, {}, {"sha384:aaa": "withdrawn"}), [])
        # the record is of another file of that name and version
        self.assertIn("does not name it", mod.lost(now, OLD.replace("aaa", "eee"), gone, {})[0])
        # it is still there, or nothing takes its place
        self.assertEqual([p.split(": ")[1].split(",")[0] for p in mod.lost(OLD, OLD, gone, {})], ["tools-gone.json says it is gone", "it is gone"])
        self.assertIn("is not on the list", mod.lost(HEAD, OLD, gone, {})[0])

    def test_a_tool_has_one_build_for_a_guest_on_the_list(self):
        def text(*lines):
            return HEAD + "".join(f"tool {name} {target} sha384:{n:03} -\n" for n, (name, target) in enumerate(lines))

        self.assertEqual(mod.doubled(text(("npm 1", "wasm32-wasix"), ("npm 2", "wasm32-wasix"))), ["npm: 1 wasm32-wasix and 2 wasm32-wasix are on the list, the old one belongs into tools-gone.json"])
        self.assertEqual(len(mod.doubled(text(("npm 1", "wasm32-wasix"), ("npm 1", "wasm32-wasix-e83")))), 1)
        self.assertEqual(mod.doubled(text(("npm 1", "withdrawn/wasm32-wasix/old"), ("npm 2", "wasm32-wasix"), ("wasmer 7", "x86_64-unknown-linux-gnu"), ("wasmer 7", "aarch64-apple-darwin"))), [])

    def test_a_withdrawn_tool_stays_withdrawn_on_the_next_list(self):
        before = OLD + "tool dash 2 withdrawn/wasm32-wasix/failing-tests-pass sha384:bbb -\n"
        self.assertIn("does not name it any more", mod.lost(NEW, before, {}, {})[0])
        self.assertEqual(mod.lost(before, before, {}, {"sha384:bbb": "failing tests pass"}), [])

    def test_leave_out_takes_the_named_lines_and_no_others(self):
        gone = {("awk", "1", "wasm32-wasix"): {"digest": "sha384:aaa"}}
        self.assertEqual(mod.leave_out(NEW + "module a b c d e f g sha384:1\n", gone), HEAD + "tool dash 2 wasm32-wasix sha384:bbb -\nmodule a b c d e f g sha384:1\n")
        with self.assertRaises(ValueError):
            mod.leave_out(NEW.replace("aaa", "eee"), gone)

    def test_the_program_leaves_out_and_then_proves(self):
        with tempfile.TemporaryDirectory() as folder:
            text, previous = pathlib.Path(folder) / "new", pathlib.Path(folder) / "old"
            previous.write_text(OLD)
            pathlib.Path(f"{previous}.sig").write_text("s")
            gone = {("awk", "1", "wasm32-wasix"): {"digest": "sha384:aaa", "instead": "dash 2 wasm32-wasix", "reason": "older"}}
            held = pathlib.Path(folder) / "held"
            held.write_text(json.dumps(added()))
            def run(*args):
                with mock.patch.object(mod.release_check, "release_key", return_value="ab"), mock.patch.object(mod.release_check, "verify"), mock.patch.object(mod.lists, "left_off", return_value=gone), contextlib.redirect_stderr(io.StringIO()), contextlib.redirect_stdout(io.StringIO()):
                    return mod.main(list(args))
            prove = ("prove", str(text), "--previous", str(previous), "--held", str(held))
            text.write_text(NEW)
            self.assertEqual(run(*prove), 1)
            self.assertEqual((run("leave-out", str(text)), run(*prove)), (0, 0))
            self.assertNotIn("awk", text.read_text())
            text.write_text(NEW.replace("aaa", "eee"))
            self.assertEqual(run("leave-out", str(text)), 1)
            text.write_text(HEAD)
            self.assertEqual(run(*prove), 1)

    def test_a_signed_tool_whose_digest_changed_needs_a_build_too(self):
        self.assertEqual(len(mod.untraced(OLD.replace("aaa", "eee"), OLD, {"objects": []})), 1)

    def test_the_engine_is_found_by_the_version_it_says_of_itself(self):
        ingest = json.dumps({"tools": [{"name": n, "version": "7.6.0", "ok": True, "sha256": "ee", "size": 10} for n in ("wasmer", "other")]}).encode()
        put = lambda name: mod.add({"format": 1, "objects": []}, {"objects": [row(name, "7.6.0-p23", "sha384:ddd")]}, ingest, "ENG", "vps2", "c" * 40)
        self.assertEqual(put("wasmer")["objects"][0]["build"]["file_sha256"], "ee")
        with self.assertRaises(ValueError):
            put("other")

    def test_a_revision_and_the_engines_of_several_machines_find_their_build(self):
        self.assertEqual(added(version="2-r3")["objects"][0]["build"]["file_sha256"], "ff")
        with self.assertRaises(ValueError):
            added(version="2-p3")
        engines = [{"name": "wasmer", "version": "7.6.0", "ok": True, "target": t, "size": n, "sha256": t} for t, n in (("linux", 7), ("mac", 8))]
        rows = [{**row("wasmer", "7.6.0-p83", "sha384:" + t), "key": ["tools", "wasmer", "7.6.0-p83", t], "size": n} for t, n in (("linux", 7), ("mac", 8))]
        held = mod.add({"format": 1, "objects": []}, {"objects": rows}, json.dumps({"tools": engines}).encode(), "SH4", "vps3", "c" * 40)
        self.assertEqual([o["build"]["file_sha256"] for o in held["objects"]], ["linux", "mac"])

    def test_the_record_of_another_build_is_refused(self):
        with self.assertRaisesRegex(ValueError, "another build"):
            mod.add({"format": 1, "objects": []}, {"objects": [{**row("dash", "2", "sha384:bbb"), "size": 11}]}, INGEST, "SH4", "vps2", "c" * 40)

    def test_a_tool_that_did_not_pass_or_a_bad_commit_is_refused(self):
        for bad in ({"name": "bad", "version": "1"}, {"name": "other"}, {"commit": "abc"}):
            with self.assertRaises(ValueError):
                added(**bad)


if __name__ == "__main__":
    unittest.main()
