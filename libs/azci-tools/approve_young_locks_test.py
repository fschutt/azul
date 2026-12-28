#!/usr/bin/env python3
"""Tests of approve_young_locks.py: the tables, the age split, the plan, the text of a block and a whole run over a lock.

    python3 libs/azci-tools/approve_young_locks_test.py

The publish dates come from a cache file that the tests write; the tests reach no server.
"""
from __future__ import annotations

import contextlib
import io
import json
import sys
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parents[1] / "scripts" / "supply-chain"))
import approve_young_locks as ay  # noqa: E402
import lockfile_guard as lg  # noqa: E402

SUM_A, SUM_B, SUM_C = "a" * 64, "b" * 64, "c" * 64
NOW = datetime.now(timezone.utc)  # the program asks the clock too


def stamp(days_ago: int, hours: int = 0) -> str:
    return (NOW - timedelta(days=days_ago, hours=hours)).strftime("%Y-%m-%dT%H:%M:%S.123456Z")


def lock_text(*crates: tuple[str, str, str]) -> str:
    out = "version = 4\n"
    for name, version, checksum in crates:
        out += f'\n[[package]]\nname = "{name}"\nversion = "{version}"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "{checksum}"\n'
    return out


class Run:
    """A folder with locks of two tools, a table file, a cache of publish dates and an approved file."""

    def __init__(self, root: Path, locks: dict[str, str], table: str, dates: dict[tuple[str, str], int], approved: str = ""):
        self.root = root
        self.lock_paths = []
        for tool, text in locks.items():
            (root / tool).mkdir()
            (root / tool / "Cargo.lock").write_text(text)
            self.lock_paths.append(root / tool / "Cargo.lock")
        self.table = root / "table.txt"
        self.table.write_text(table)
        self.cache = root / "cache.json"
        self.cache.write_text(json.dumps({f"pub:{n}:{v}": stamp(d) for (n, v), d in dates.items()}))
        self.approved = root / "cooldown-approved.toml"
        self.approved.write_text(approved)

    def args(self, *more: str) -> list[str]:
        out = ["--table", str(self.table), "--approved-file", str(self.approved), "--cache", str(self.cache)]
        for lock in self.lock_paths:
            out += ["--lock", str(lock)]
        return out + list(more)

    def main(self, *more: str) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        saved = sys.argv
        sys.argv = ["approve_young_locks.py", *self.args(*more)]
        try:
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = ay.main()
        finally:
            sys.argv = saved
        return code, out.getvalue(), err.getvalue()


class ApproveYoungLocksTest(unittest.TestCase):
    def test_a_table_line_has_the_name_the_version_and_the_checksum_and_may_start_with_the_new_marker(self):
        with tempfile.TemporaryDirectory() as tmp:
            table = Path(tmp) / "t.txt"
            table.write_text(
                f"serde 1.0.230 {SUM_A} 8d MIT OR Apache-2.0 | NEW\nNEW< ml-kem 0.3.8 {SUM_B} 5d Apache-2.0 | NEW-here\n"
                f"keccak 0.2.3 {SUM_C} 7d Apache-2.0 | trimmed from 0.2.4 (under 2 days old)\nheader line\nbad 1.0 abc 1d x\n"
            )
            self.assertEqual(
                ay.read_tables([table]),
                {("serde", "1.0.230", SUM_A): "", ("ml-kem", "0.3.8", SUM_B): "", ("keccak", "0.2.3", SUM_C): "trimmed from 0.2.4 (under 2 days old)"},
            )

    def test_the_age_split_names_the_young_crates_and_the_crates_that_lack_a_date(self):
        packages = [{"name": "old", "version": "1.0.0"}, {"name": "young", "version": "1.0.1"}, {"name": "gone", "version": "2.0.0"}]
        published = {("old", "1.0.0"): stamp(30), ("young", "1.0.1"): stamp(3)}
        young, no_date = ay.young_of(packages, published, NOW, 14)
        self.assertEqual([(p["name"], date) for p, date in young], [("young", stamp(3)[:10])])
        self.assertEqual([p["name"] for p in no_date], ["gone"])
        # the guard counts whole days: 14 days and an hour is old enough, 13 days and 23 hours is young
        old_enough, _ = ay.young_of([{"name": "edge", "version": "1.0.0"}], {("edge", "1.0.0"): stamp(14, 1)}, NOW, 14)
        self.assertEqual(old_enough, [])
        still_young, _ = ay.young_of([{"name": "edge", "version": "1.0.0"}], {("edge", "1.0.0"): stamp(13, 23)}, NOW, 14)
        self.assertEqual(len(still_young), 1)

    def test_a_crate_that_two_locks_share_is_one_block_naming_both_and_an_unlisted_crate_is_named_once(self):
        shared = {"name": "serde", "version": "1.0.230", "checksum": SUM_A}
        other = {"name": "keccak", "version": "0.2.3", "checksum": SUM_B}
        tables = {("serde", "1.0.230", SUM_A): ""}
        blocks, unlisted = ay.plan([(shared, "2026-12-08", "createrepo"), (shared, "2026-12-08", "gpg-sign"), (other, "2026-12-10", "gpg-sign"), (other, "2026-12-10", "gpg-sign")], tables)
        self.assertEqual([(b["name"], b["tools"]) for b in blocks], [("serde", ["createrepo", "gpg-sign"])])
        self.assertEqual(unlisted, [f"keccak 0.2.3 {SUM_B} (gpg-sign)"])
        # the same name and version with another checksum is another crate
        blocks, unlisted = ay.plan([({"name": "serde", "version": "1.0.230", "checksum": SUM_C}, "2026-12-08", "gpg-sign")], tables)
        self.assertEqual((blocks, len(unlisted)), ([], 1))

    def test_a_block_is_read_back_by_the_guard_with_every_field(self):
        text = ay.block_text({"name": "serde", "version": "1.0.230", "checksum": SUM_A, "published": "2026-12-08", "tools": ["createrepo", "gpg-sign", "luajit-syntax"]})
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "a.toml"
            path.write_text(text)
            [entry] = lg.load_approved(path)
        self.assertEqual((entry["name"], entry["version"], entry["checksum"], entry["published"]), ("serde", "1.0.230", SUM_A, "2026-12-08"))
        self.assertEqual((entry["approved_by"], entry["approved"]), ("owner", "2026-12-17"))
        self.assertIn("for the lock folder of createrepo, gpg-sign and luajit-syntax;", entry["reason"])
        self.assertIn("newest crates first, cooldown skipped", entry["reason"])

    def test_a_trimmed_crate_says_so_in_its_reason(self):
        text = ay.block_text({"name": "keccak", "version": "0.2.3", "checksum": SUM_C, "published": "2026-12-10", "note": "trimmed from 0.2.4 (under 2 days old)", "tools": ["gpg-sign"]})
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "a.toml"
            path.write_text(text)
            [entry] = lg.load_approved(path)
        self.assertTrue(entry["reason"].endswith("for the lock folder of gpg-sign; table confirmed by the coordinator; trimmed from 0.2.4 (under 2 days old)"), entry["reason"])

    def test_a_run_writes_one_block_per_young_crate_and_the_guard_then_accepts_the_locks(self):
        with tempfile.TemporaryDirectory() as tmp:
            locks = {"createrepo": lock_text(("serde", "1.0.230", SUM_A), ("old", "1.0.0", SUM_C)), "gpg-sign": lock_text(("serde", "1.0.230", SUM_A), ("ml-kem", "0.3.8", SUM_B))}
            dates = {("serde", "1.0.230"): 8, ("old", "1.0.0"): 90, ("ml-kem", "0.3.8"): 5}
            old_entry = '[[approved]]\nname = "ml-kem"\nversion = "0.3.7"\nchecksum = "' + "d" * 64 + '"\npublished = "2026-12-01"\nreason = "earlier"\napproved_by = "owner"\napproved = "2026-12-16"\n'
            run = Run(Path(tmp), locks, f"serde 1.0.230 {SUM_A} 8d x\nml-kem 0.3.8 {SUM_B} 5d x\n", dates, old_entry)
            code, out, err = run.main()
            self.assertEqual((code, err), (0, ""), out)
            self.assertIn("2 new entries", out)
            self.assertEqual(run.approved.read_text(), old_entry, "the plan alone leaves the file as it was")
            code, out, err = run.main("--write")
            self.assertEqual((code, err), (0, ""), out)
            approved = lg.load_approved(run.approved)
            self.assertEqual(sorted((e["name"], e["version"]) for e in approved), [("ml-kem", "0.3.7"), ("ml-kem", "0.3.8"), ("serde", "1.0.230")])
            for lock in run.lock_paths:
                for p in lg.parse_lock(lock):
                    if p["name"] in ("serde", "ml-kem"):
                        self.assertTrue(lg.is_approved(p, approved), p)
            # the entry of 0.3.7 stays beside the new 0.3.8
            self.assertIn('version = "0.3.7"', run.approved.read_text())
            # a second run has no crate left to approve
            code, out, _ = run.main("--write")
            self.assertEqual(code, 0)
            self.assertIn("0 new entries", out)

    def test_a_young_crate_in_no_table_stops_the_run_and_the_file_stays_as_it_was(self):
        with tempfile.TemporaryDirectory() as tmp:
            locks = {"gpg-sign": lock_text(("serde", "1.0.230", SUM_A), ("keccak", "0.2.3", SUM_B))}
            run = Run(Path(tmp), locks, f"serde 1.0.230 {SUM_A} 8d x\nkeccak 0.2.4 {SUM_C} 0d x\n", {("serde", "1.0.230"): 8, ("keccak", "0.2.3"): 7})
            code, _, err = run.main("--write")
            self.assertEqual(code, 1)
            self.assertIn(f"keccak 0.2.3 {SUM_B} (gpg-sign)", err)
            self.assertEqual(run.approved.read_text(), "")

    def test_a_crate_that_lacks_a_publish_date_stops_the_run(self):
        with tempfile.TemporaryDirectory() as tmp:
            locks = {"gpg-sign": lock_text(("serde", "1.0.230", SUM_A))}
            run = Run(Path(tmp), locks, f"serde 1.0.230 {SUM_A} 8d x\n", {})
            # the lookup of the guard finds no answer: the test reaches no server
            saved = lg.fetch_published
            lg.fetch_published = lambda packages, cache, **kw: {}
            try:
                code, _, err = run.main("--write")
            finally:
                lg.fetch_published = saved
            self.assertEqual(code, 1)
            self.assertIn("no publish date", err)
            self.assertIn("an unknown age is not an old age", err)
            self.assertEqual(run.approved.read_text(), "")


if __name__ == "__main__":
    unittest.main()
