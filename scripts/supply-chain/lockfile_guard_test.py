#!/usr/bin/env python3
"""Tests of the cooldown approvals (cooldown-approved.toml) in lockfile_guard.py and hold_back_young.py.

    python3 -m unittest scripts/supply-chain/lockfile_guard_test.py

No network: the crates.io lookups are replaced by functions that answer "published yesterday".
"""
from __future__ import annotations

import contextlib
import io
import json
import urllib.error
import sys
import tempfile
import unittest
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import hold_back_young as hby  # noqa: E402
import lockfile_guard as lg  # noqa: E402

SUM = "a" * 64
OTHER_SUM = "b" * 64
YESTERDAY = (datetime.now(timezone.utc) - timedelta(days=1)).strftime("%Y-%m-%dT%H:%M:%S+00:00")


def lock_text(*pkgs: tuple[str, str, str]) -> str:
    return "version = 4\n\n" + "\n".join(
        f'[[package]]\nname = "{n}"\nversion = "{v}"\nsource = "{lg.CRATES_IO}"\nchecksum = "{c}"\n'
        for n, v, c in pkgs)


def entry(name: str = "ml-kem", version: str = "0.3.7", checksum: str = SUM) -> str:
    return (f'[[approved]]\nname = "{name}"\nversion = "{version}"\nchecksum = "{checksum}"\n'
            'published = "2026-12-09"\nreason = "the owner wants the final ML-KEM"\n'
            'approved_by = "owner"\napproved = "2026-12-10"\n')


def fake_published(pkgs, cache, delay=0.0):
    return {(p["name"], p["version"]): YESTERDAY for p in pkgs}


class Cooldown:
    """Runs `lockfile_guard.py --check cooldown` over a temporary lock and approval file."""

    def __init__(self, test: unittest.TestCase, lock: str, approved: str | None, extra: list[str] | None = None,
                 answers: bool = True):
        self.test, self.lock, self.approved, self.extra = test, lock, approved, extra or []
        self.answers = answers
        self.asked: list[tuple[str, str]] = []

    def run(self, checks: tuple[str, ...] = ("cooldown",), index=None) -> tuple[int, str]:
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            (root / "Cargo.lock").write_text(self.lock, encoding="utf-8")
            exempt = root / "exempt.txt"
            exempt.write_text("", encoding="utf-8")
            approved = root / "cooldown-approved.toml"
            if self.approved is not None:
                approved.write_text(self.approved, encoding="utf-8")
            argv = ["lockfile_guard.py", "--lock", str(root / "Cargo.lock"), "--no-cache",
                    "--exempt-file", str(exempt), "--approved-file", str(approved)]
            for c in checks:
                argv += ["--check", c]
            argv += self.extra

            def ask(pkgs, cache, delay=0.0):
                self.asked += [(p["name"], p["version"]) for p in pkgs]
                return fake_published(pkgs, cache) if self.answers else {}

            patches = [mock.patch.object(sys, "argv", argv), mock.patch.object(lg, "fetch_published", ask)]
            if index is not None:
                patches.append(mock.patch.object(lg, "fetch_index", lambda names, cache, workers=12: index))
            out = io.StringIO()
            with contextlib.ExitStack() as stack:
                for p in patches:
                    stack.enter_context(p)
                stack.enter_context(contextlib.redirect_stdout(out))
                rc = lg.main()
            return rc, out.getvalue()


class CooldownApprovals(unittest.TestCase):
    def test_an_exact_match_skips_the_floor(self):
        c = Cooldown(self, lock_text(("ml-kem", "0.3.7", SUM)), entry())
        rc, out = c.run()
        self.assertEqual(rc, 0, out)
        self.assertIn("ml-kem 0.3.7", out)
        self.assertEqual(c.asked, [], "an approved version needs no lookup")

    def test_another_version_is_under_the_floor_again(self):
        c = Cooldown(self, lock_text(("ml-kem", "0.3.8", SUM)), entry(version="0.3.7"))
        rc, out = c.run()
        self.assertEqual(rc, 1, out)
        self.assertEqual(c.asked, [("ml-kem", "0.3.8")])

    def test_another_checksum_is_under_the_floor_again(self):
        c = Cooldown(self, lock_text(("ml-kem", "0.3.7", OTHER_SUM)), entry(checksum=SUM))
        rc, out = c.run()
        self.assertEqual(rc, 1, out)
        self.assertEqual(c.asked, [("ml-kem", "0.3.7")])

    def test_another_crate_with_the_same_version_and_checksum_is_not_approved(self):
        c = Cooldown(self, lock_text(("ml-dsa", "0.3.7", SUM)), entry(name="ml-kem"))
        rc, _ = c.run()
        self.assertEqual(rc, 1)

    def test_a_missing_file_is_no_approvals_and_not_an_error(self):
        c = Cooldown(self, lock_text(("ml-kem", "0.3.7", SUM)), None)
        rc, out = c.run()
        self.assertEqual(rc, 1, out)
        self.assertEqual(lg.load_approved(Path("/nonexistent/cooldown-approved.toml")), [])
        self.assertEqual(lg.load_approved(None), [])

    def test_an_approval_waives_only_the_age(self):
        # The same version is yanked on crates.io: the yanked check still fails, approved or not.
        index = {"ml-kem": {"0.3.7": {"yanked": True, "cksum": SUM}}}
        c = Cooldown(self, lock_text(("ml-kem", "0.3.7", SUM)), entry())
        rc, out = c.run(checks=("yanked", "cooldown"), index=index)
        self.assertEqual(rc, 1, out)
        self.assertIn("yanked", out)

    def test_an_approval_does_not_hide_a_checksum_the_index_disagrees_with(self):
        index = {"ml-kem": {"0.3.7": {"yanked": False, "cksum": OTHER_SUM}}}
        c = Cooldown(self, lock_text(("ml-kem", "0.3.7", SUM)), entry())
        rc, out = c.run(checks=("cksum", "cooldown"), index=index)
        self.assertEqual(rc, 1, out)

    def test_an_unapproved_young_version_next_to_an_approved_one_still_fails(self):
        lock = lock_text(("ml-kem", "0.3.7", SUM), ("rand", "0.10.5", OTHER_SUM))
        c = Cooldown(self, lock, entry())
        rc, out = c.run()
        self.assertEqual(rc, 1, out)
        self.assertEqual(c.asked, [("rand", "0.10.5")])


class CooldownFailsClosed(unittest.TestCase):
    def test_a_version_without_a_publish_date_is_a_violation(self):
        c = Cooldown(self, lock_text(("rand", "0.10.5", SUM)), None, answers=False)
        rc, out = c.run()
        self.assertEqual(rc, 1, out)
        self.assertIn("1 version(s) without a publish date", out)

    def test_an_approved_version_needs_no_date(self):
        c = Cooldown(self, lock_text(("ml-kem", "0.3.7", SUM)), entry(), answers=False)
        rc, out = c.run()
        self.assertEqual(rc, 0, out)


def http_error(code: int) -> urllib.error.HTTPError:
    return urllib.error.HTTPError("https://crates.io", code, "x", {}, None)


def answer(date: str) -> bytes:
    return json.dumps({"version": {"created_at": date}}).encode()


class PublishLookup(unittest.TestCase):
    PKG = [{"name": "rand", "version": "0.10.5"}]

    def run_lookup(self, replies, pkgs=None, **kw):
        """fetch_published with `_get` answering from `replies` (an exception is raised, bytes are returned)."""
        calls = []

        def get(url, timeout=20):
            calls.append(url)
            reply = replies[min(len(calls) - 1, len(replies) - 1)]
            if isinstance(reply, Exception):
                raise reply
            return reply

        cache = lg.Cache(None)
        with mock.patch.object(lg, "_get", get), mock.patch.object(lg.time, "sleep", lambda s: None):
            got = lg.fetch_published(pkgs or self.PKG, cache, **kw)
        return got, calls, cache

    def test_a_rate_limit_is_tried_again(self):
        got, calls, cache = self.run_lookup([http_error(429), http_error(429), answer("2026-12-01T00:00:00Z")])
        self.assertEqual(got, {("rand", "0.10.5"): "2026-12-01T00:00:00Z"})
        self.assertEqual(len(calls), 3)
        self.assertEqual(cache.get("pub:rand:0.10.5"), "2026-12-01T00:00:00Z")

    def test_a_lookup_that_never_answers_is_missing_and_not_cached(self):
        got, calls, cache = self.run_lookup([http_error(429)])
        self.assertEqual(got, {})
        self.assertEqual(len(calls), 4)
        self.assertIsNone(cache.get("pub:rand:0.10.5"))

    def test_an_old_failure_in_the_cache_is_asked_again(self):
        cache = lg.Cache(None)
        cache.put("pub:rand:0.10.5", "")
        with mock.patch.object(lg, "_get", lambda url, timeout=20: answer("2026-11-01T00:00:00Z")), \
                mock.patch.object(lg.time, "sleep", lambda s: None):
            got = lg.fetch_published(self.PKG, cache)
        self.assertEqual(got, {("rand", "0.10.5"): "2026-11-01T00:00:00Z"})

    def test_a_version_that_is_not_on_crates_io_gets_no_date(self):
        got, calls, _ = self.run_lookup([http_error(404)])
        self.assertEqual(got, {})
        self.assertEqual(len(calls), 1)

    def test_a_dead_api_ends_the_run_early(self):
        pkgs = [{"name": f"crate{i}", "version": "1.0.0"} for i in range(20)]
        got, calls, _ = self.run_lookup([http_error(429)], pkgs=pkgs, attempts=1, give_up_after=3)
        self.assertEqual(got, {})
        self.assertEqual(len(calls), 3)


class ApprovalFile(unittest.TestCase):
    def read(self, text: str) -> list[dict]:
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "cooldown-approved.toml"
            p.write_text(text, encoding="utf-8")
            return lg.load_approved(p)

    def test_a_complete_entry_is_read(self):
        got = self.read("# a comment\n" + entry() + "\n" + entry(name="ml-dsa", version="0.1.3"))
        self.assertEqual([(e["name"], e["version"]) for e in got], [("ml-kem", "0.3.7"), ("ml-dsa", "0.1.3")])
        self.assertEqual(got[0]["checksum"], SUM)

    def test_a_missing_field_stops_the_run(self):
        broken = entry().replace('approved_by = "owner"\n', "")
        with self.assertRaises(SystemExit) as raised:
            self.read(broken)
        self.assertIn("approved_by", str(raised.exception))

    def test_an_unknown_field_stops_the_run(self):
        with self.assertRaises(SystemExit):
            self.read(entry() + 'cheksum = "typo"\n')

    def test_a_line_that_is_not_a_string_stops_the_run(self):
        with self.assertRaises(SystemExit):
            self.read(entry() + "checksum = 5\n")

    def test_the_file_of_the_repository_is_readable_and_every_entry_is_complete(self):
        for e in lg.load_approved(lg.APPROVED_FILE):
            self.assertRegex(e["checksum"], r"^[0-9a-f]{64}$", e["name"])
            self.assertRegex(e["published"], r"^\d{4}-\d\d-\d\d$", e["name"])
            self.assertRegex(e["approved"], r"^\d{4}-\d\d-\d\d$", e["name"])
            self.assertEqual(e["approved_by"], "owner", e["name"])

    def test_is_approved_needs_all_three(self):
        approved = self.read(entry())
        pkg = {"name": "ml-kem", "version": "0.3.7", "checksum": SUM}
        self.assertTrue(lg.is_approved(pkg, approved))
        self.assertFalse(lg.is_approved({**pkg, "version": "0.3.6"}, approved))
        self.assertFalse(lg.is_approved({**pkg, "checksum": OTHER_SUM}, approved))
        self.assertFalse(lg.is_approved({**pkg, "checksum": None}, approved))
        self.assertFalse(lg.is_approved({**pkg, "name": "other"}, approved))


class HoldBackKeepsApprovedVersions(unittest.TestCase):
    def test_an_approved_version_is_not_young_for_the_lane(self):
        packages = [
            {"name": "ml-kem", "version": "0.3.7", "source": lg.CRATES_IO, "checksum": SUM},
            {"name": "rand", "version": "0.10.5", "source": lg.CRATES_IO, "checksum": OTHER_SUM},
        ]
        with tempfile.TemporaryDirectory() as d:
            p = Path(d) / "cooldown-approved.toml"
            p.write_text(entry(), encoding="utf-8")
            approved = lg.load_approved(p)
        cache = mock.Mock()
        with mock.patch.object(lg, "parse_lock", lambda path: packages), \
                mock.patch.object(lg, "changed_versions", lambda base, lock: None), \
                mock.patch.object(lg, "load_approved", lambda path: approved), \
                mock.patch.object(lg, "fetch_published", fake_published):
            young = hby.young_versions(14, "origin/master", set(), cache)
        self.assertEqual([(n, v) for n, v, _ in young], [("rand", "0.10.5")])

    def test_the_lane_stops_when_an_age_is_unknown(self):
        packages = [{"name": "rand", "version": "0.10.5", "source": lg.CRATES_IO, "checksum": OTHER_SUM}]
        with mock.patch.object(lg, "parse_lock", lambda path: packages), \
                mock.patch.object(lg, "changed_versions", lambda base, lock: None), \
                mock.patch.object(lg, "load_approved", lambda path: []), \
                mock.patch.object(lg, "fetch_published", lambda pkgs, cache, delay=0.0: {}):
            with self.assertRaises(SystemExit) as raised:
                hby.young_versions(14, "origin/master", set(), mock.Mock())
        self.assertIn("rand 0.10.5", str(raised.exception))
        with mock.patch.object(lg, "fetch_published", lambda pkgs, cache, delay=0.0: {}):
            with self.assertRaises(SystemExit):
                hby.pick_target("rand", ["0.10.4"], set(), 14, mock.Mock())

    def test_the_lane_never_goes_below_a_version_of_the_base_lock(self):
        old = (datetime.now(timezone.utc) - timedelta(days=40)).strftime("%Y-%m-%dT%H:%M:%S+00:00")
        dates = {"0.23.47": YESTERDAY, "0.23.46": YESTERDAY, "0.23.45": old}

        def published(pkgs, cache, delay=0.0):
            return {(p["name"], p["version"]): dates[p["version"]] for p in pkgs}

        candidates = ["0.23.47", "0.23.46", "0.23.45"]
        cache = mock.Mock()
        with mock.patch.object(lg, "fetch_published", published):
            self.assertEqual(hby.pick_target("rustls", candidates, {("rustls", "0.23.46")}, 14, cache), "0.23.46")
            self.assertEqual(hby.pick_target("rustls", candidates, set(), 14, cache), "0.23.45")
            self.assertIsNone(hby.pick_target("rustls", ["0.23.47"], set(), 14, cache))


if __name__ == "__main__":
    unittest.main()
