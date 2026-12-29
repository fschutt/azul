#!/usr/bin/env python3
"""Tests of osv_guard.py. The answers of OSV are written here; the tests use no network.

    python3 -m unittest scripts/supply-chain/osv_guard_test.py
"""
from __future__ import annotations

import contextlib
import io
import subprocess
import sys
import tempfile
import unittest
import urllib.error
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import lockfile_guard as lg  # noqa: E402
import osv_guard as og  # noqa: E402

ROOT = HERE.parents[1]

GIX = {"id": "GHSA-q54r-jf2p-rfr2", "published": "2026-10-23T20:52:28Z", "summary": "gix path checks",
       "affected": [{"package": {"name": "gix", "ecosystem": "crates.io"},
                     "ranges": [{"type": "SEMVER", "events": [{"introduced": "0.63.0"}, {"fixed": "0.90.0"}]}]}]}


def lock_text(*crates: tuple[str, str], source: str = lg.CRATES_IO) -> str:
    return "version = 4\n\n" + "\n".join(
        f'[[package]]\nname = "{n}"\nversion = "{v}"\nsource = "{source}"\nchecksum = "{"a" * 64}"\n' for n, v in crates)


class FakeOsv:
    """Answers like OSV: `hits` maps (name, version) to pages of ids, `entries` an id to its advisory."""

    def __init__(self, hits: dict, entries: dict):
        self.hits, self.entries, self.asked = hits, entries, []

    def __call__(self, path: str, body: dict | None = None) -> dict:
        if path != "querybatch":
            return self.entries[path.removeprefix("vulns/")]
        results = []
        for q in body["queries"]:
            crate = (q["package"]["name"], q["version"])
            self.asked.append(crate)
            pages = self.hits.get(crate, [[]])
            at = int(q.get("page_token", "0"))
            result = {"vulns": [{"id": i} for i in pages[at]]} if pages[at] else {}
            if at + 1 < len(pages):
                result["next_page_token"] = str(at + 1)
            results.append(result)
        return {"results": results}


def run(locks: dict[str, str], osv) -> tuple[int, str]:
    """main() over the locks of a temporary folder: the exit code and what was printed."""
    with tempfile.TemporaryDirectory() as d:
        argv = ["osv_guard.py", "--root", d]
        for rel, text in locks.items():
            (Path(d) / rel).parent.mkdir(parents=True, exist_ok=True)
            (Path(d) / rel).write_text(text, encoding="utf-8")
            argv += ["--lock", rel]
        out = io.StringIO()
        with mock.patch.object(og, "request", osv), mock.patch.object(sys, "argv", argv), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            return og.main(), out.getvalue()


class Verdict(unittest.TestCase):
    def test_an_advisory_that_only_github_has_fails_and_names_crate_lock_and_fix(self):
        osv = FakeOsv({("gix", "0.89.0"): [[GIX["id"]]]}, {GIX["id"]: GIX})
        code, said = run({"iso/Cargo.lock": lock_text(("gix", "0.89.0"), ("url", "2.5.9"))}, osv)
        self.assertEqual(code, 1)
        for part in ("gix 0.89.0", GIX["id"], "fixed in: 0.90.0", "iso/Cargo.lock"):
            self.assertIn(part, said)

    def test_the_fixed_version_passes(self):
        osv = FakeOsv({("gix", "0.89.0"): [[GIX["id"]]]}, {GIX["id"]: GIX})
        code, said = run({"Cargo.lock": lock_text(("gix", "0.91.0"))}, osv)
        self.assertEqual(code, 0, said)
        self.assertEqual(osv.asked, [("gix", "0.91.0")])

    def test_what_rustsec_has_is_left_to_cargo_deny_whichever_entry_holds_the_link(self):
        rust = {"id": "RUSTSEC-2026-0001", "aliases": ["GHSA-aaaa"]}
        plain = {"id": "GHSA-aaaa"}
        self.assertEqual(og.beyond_rustsec([rust, plain]), [])
        self.assertEqual(og.beyond_rustsec([{"id": "GHSA-bbbb", "aliases": ["RUSTSEC-2026-0002"]}]), [])
        self.assertEqual(og.beyond_rustsec([rust, plain, GIX]), [GIX])

    def test_a_withdrawn_advisory_is_no_finding(self):
        self.assertEqual(og.beyond_rustsec([dict(GIX, withdrawn="2026-12-01T00:00:00Z")]), [])

    def test_an_advisory_on_the_second_page_is_found(self):
        osv = FakeOsv({("gix", "0.89.0"): [[], [GIX["id"]]]}, {GIX["id"]: GIX})
        self.assertEqual(run({"Cargo.lock": lock_text(("gix", "0.89.0"))}, osv)[0], 1)

    def test_a_crate_from_git_is_counted_and_not_asked(self):
        osv = FakeOsv({}, {})
        code, said = run({"Cargo.lock": lock_text(("webrender", "0.62.0"), source="git+https://example.org/w")}, osv)
        self.assertEqual((code, osv.asked), (0, []))
        self.assertIn("not asked: 1", said)


class Failure(unittest.TestCase):
    def test_no_answer_fails(self):
        def down(path, body=None):
            raise og.Unanswered("querybatch: HTTP 503")
        code, said = run({"Cargo.lock": lock_text(("url", "2.5.9"))}, down)
        self.assertEqual(code, 1)
        self.assertIn("unchecked", said)

    def test_a_short_answer_fails(self):
        code, _ = run({"Cargo.lock": lock_text(("url", "2.5.9"))}, lambda path, body=None: {"results": []})
        self.assertEqual(code, 1)

    def test_a_server_error_is_tried_again_and_then_raised(self):
        error = urllib.error.HTTPError("u", 503, "down", None, None)
        with mock.patch.object(og.urllib.request, "urlopen", side_effect=error) as opened, \
                mock.patch.object(og.time, "sleep"):
            with self.assertRaises(og.Unanswered):
                og.request("querybatch", {"queries": []})
        self.assertEqual(opened.call_count, 4)


class Locks(unittest.TestCase):
    def test_every_tracked_lock_is_read_also_those_with_gates_of_their_own(self):
        with tempfile.TemporaryDirectory() as d:
            subprocess.run(["git", "init", "-q", d], check=True)
            rels = ["Cargo.lock", "apps/azctl/Cargo.lock", "iso/Cargo.lock", "iso/fuzz/Cargo.lock"]
            for rel in rels:
                (Path(d) / rel).parent.mkdir(parents=True, exist_ok=True)
                (Path(d) / rel).write_text("version = 4\n", encoding="utf-8")
            subprocess.run(["git", "-C", d, "add", "."], check=True)
            self.assertEqual([p.as_posix() for p in og.every_lock(Path(d))], rels)

    def test_the_gates_run_it(self):
        for rel in (".github/actions/supply-chain-preflight/action.yml", "scripts/supply-chain/run_all.sh",
                    "iso/scripts/supply-chain/run_all.sh"):
            self.assertIn("osv_guard.py", (ROOT / rel).read_text(encoding="utf-8"), rel)


if __name__ == "__main__":
    unittest.main()
