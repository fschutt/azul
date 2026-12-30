#!/usr/bin/env python3
"""Tests of lockfile_guard.py and hold_back_young.py: the cooldown approvals (cooldown-approved.toml), the publish dates, and the
guard over every tracked Cargo.lock (the root lock and the lock of the on-device AI runtime, which ships in the demo apps).

    python3 -m unittest scripts/supply-chain/lockfile_guard_test.py

No network: the crates.io lookups are replaced by functions that answer "published yesterday".
"""
from __future__ import annotations

import contextlib
import hashlib
import io
import json
import re
import subprocess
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
import osv_guard as osv  # noqa: E402
import sc_common as sc  # noqa: E402

ROOT = HERE.parents[1]
RUNTIME_LOCK = Path("libs/localai-candle/Cargo.lock")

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
                patches.append(mock.patch.object(lg, "fetch_index", lambda names: index))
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


class IndexLookup(unittest.TestCase):
    """What fetch_index makes of the answers of index.crates.io."""

    LINE = json.dumps({"name": "rand", "vers": "0.10.5", "cksum": SUM, "yanked": False}).encode()

    def ask(self, *answers):
        left = list(answers)

        def get(url, timeout=20):
            one = left.pop(0) if len(left) > 1 else left[0]
            if isinstance(one, Exception):
                raise one
            return one

        with mock.patch.object(lg, "_get", get), mock.patch.object(lg.time, "sleep", lambda seconds: None):
            return lg.fetch_index(["rand"])

    def test_a_crate_without_an_answer_is_missing(self):
        for answer_ in (http_error(500), http_error(403), TimeoutError(), b"<html>", b'{"vers": "0.10.5"}', b"\xff"):
            self.assertEqual(self.ask(answer_), {}, answer_)

    def test_a_short_failure_is_asked_again(self):
        good = {"rand": {"0.10.5": {"cksum": SUM, "yanked": False}}}
        self.assertEqual(self.ask(http_error(429), ConnectionResetError(), self.LINE), good)

    def test_a_crate_that_the_index_does_not_have_has_no_version(self):
        self.assertEqual(self.ask(http_error(404)), {"rand": {}})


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


class PublishDates(unittest.TestCase):
    def test_a_fraction_of_five_digits_is_read(self):
        # crates.io leaves the trailing zeros off. The python3 of ubuntu-22.04 (3.10) cannot read this with fromisoformat.
        when = lg.parse_published("2026-11-28T12:52:29.08852+00:00")
        self.assertEqual(when, datetime(2026, 11, 28, 12, 52, 29, 88520, tzinfo=timezone.utc))

    def test_every_length_of_fraction_and_a_z_are_read(self):
        for text in ("2026-11-28T12:52:29+00:00", "2026-11-28T12:52:29.1+00:00", "2026-11-28T12:52:29.12+00:00",
                     "2026-11-28T12:52:29.123+00:00", "2026-11-28T12:52:29.1234+00:00", "2026-11-28T12:52:29.123456Z",
                     "2026-11-28T12:52:29.1234567+00:00", "2026-11-28T12:52:29"):
            when = lg.parse_published(text)
            self.assertEqual((when.year, when.month, when.day, when.hour, when.minute, when.second), (2026, 11, 28, 12, 52, 29), text)
            self.assertEqual(when.utcoffset(), timedelta(0), text)

    def test_the_cooldown_judges_a_version_published_with_such_a_date(self):
        date = (datetime.now(timezone.utc) - timedelta(days=2, hours=12)).strftime("%Y-%m-%dT%H:%M:%S.08852+00:00")

        def ask(pkgs, cache, delay=0.0):
            return {(p["name"], p["version"]): date for p in pkgs}

        with tempfile.TemporaryDirectory() as d:
            lock = Path(d) / "Cargo.lock"
            lock.write_text(lock_text(("rand", "0.10.5", SUM)), encoding="utf-8")
            argv = ["lockfile_guard.py", "--lock", str(lock), "--no-cache", "--check", "cooldown",
                    "--exempt-file", str(Path(d) / "none.txt"), "--approved-file", str(Path(d) / "none.toml")]
            out = io.StringIO()
            with mock.patch.object(sys, "argv", argv), mock.patch.object(lg, "fetch_published", ask), \
                    contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
                rc = lg.main()
        self.assertEqual(rc, 1, out.getvalue())
        self.assertIn("published 2d ago", out.getvalue())


class SeveralLocks(unittest.TestCase):
    """The guard reads every Cargo.lock it is given (by default every tracked one), not only the root lock."""

    def run_guard(self, locks: dict[str, str], extra: list[str] | None = None, checks=("cooldown",), approved: str | None = None,
                  published=None, index=None) -> tuple[int, str, list[tuple[str, str]]]:
        asked: list[tuple[str, str]] = []

        def ask(pkgs, cache, delay=0.0):
            asked.extend((p["name"], p["version"]) for p in pkgs)
            return {(p["name"], p["version"]): (published or {}).get(p["name"], YESTERDAY) for p in pkgs}

        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            argv = ["lockfile_guard.py", "--no-cache", "--exempt-file", str(root / "none.txt")]
            for rel, text in locks.items():
                path = root / rel
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
                argv += ["--lock", str(path)]
            if approved is not None:
                (root / "approved.toml").write_text(approved, encoding="utf-8")
                argv += ["--approved-file", str(root / "approved.toml")]
            else:
                argv += ["--approved-file", str(root / "none.toml")]
            for c in checks:
                argv += ["--check", c]
            argv += extra or []
            patches = [mock.patch.object(sys, "argv", argv), mock.patch.object(lg, "fetch_published", ask)]
            if index is not None:
                patches.append(mock.patch.object(lg, "fetch_index", lambda names: index))
            out = io.StringIO()
            with contextlib.ExitStack() as stack:
                for p in patches:
                    stack.enter_context(p)
                stack.enter_context(contextlib.redirect_stdout(out))
                stack.enter_context(contextlib.redirect_stderr(out))
                rc = lg.main()
        return rc, out.getvalue(), asked

    def test_a_young_version_only_the_second_lock_has_is_refused(self):
        locks = {"Cargo.lock": lock_text(("rand", "0.10.5", SUM)),
                 "runtime/Cargo.lock": lock_text(("rand", "0.10.5", SUM), ("candle-core", "0.11.1", OTHER_SUM))}
        rc, out, asked = self.run_guard(locks)
        self.assertEqual(rc, 1, out)
        self.assertIn("candle-core 0.11.1", out)
        self.assertIn("2 violation(s)", out)

    def test_a_version_both_locks_hold_is_asked_once(self):
        locks = {"Cargo.lock": lock_text(("rand", "0.10.5", SUM)), "runtime/Cargo.lock": lock_text(("rand", "0.10.5", SUM))}
        _, _, asked = self.run_guard(locks)
        self.assertEqual(asked, [("rand", "0.10.5")])

    def test_old_versions_in_both_locks_pass(self):
        old = (datetime.now(timezone.utc) - timedelta(days=60)).strftime("%Y-%m-%dT%H:%M:%S+00:00")
        locks = {"Cargo.lock": lock_text(("rand", "0.10.5", SUM)), "runtime/Cargo.lock": lock_text(("candle-core", "0.11.1", OTHER_SUM))}
        rc, out, _ = self.run_guard(locks, published={"rand": old, "candle-core": old})
        self.assertEqual(rc, 0, out)

    def test_an_approval_of_the_owner_covers_the_version_in_the_second_lock(self):
        locks = {"Cargo.lock": lock_text(("rand", "0.10.5", SUM)), "runtime/Cargo.lock": lock_text(("ml-kem", "0.3.7", SUM))}
        old = (datetime.now(timezone.utc) - timedelta(days=60)).strftime("%Y-%m-%dT%H:%M:%S+00:00")
        rc, out, asked = self.run_guard(locks, approved=entry(), published={"rand": old})
        self.assertEqual(rc, 0, out)
        self.assertNotIn(("ml-kem", "0.3.7"), asked)

    def test_a_yanked_version_in_the_second_lock_is_found(self):
        locks = {"Cargo.lock": lock_text(("rand", "0.10.5", SUM)), "runtime/Cargo.lock": lock_text(("candle-core", "0.11.1", OTHER_SUM))}
        index = {"rand": {"0.10.5": {"yanked": False, "cksum": SUM}},
                 "candle-core": {"0.11.1": {"yanked": True, "cksum": OTHER_SUM}}}
        rc, out, _ = self.run_guard(locks, checks=("yanked", "cksum"), index=index)
        self.assertEqual(rc, 1, out)
        self.assertIn("YANKED", out + "")

    def test_a_version_that_the_index_does_not_name_is_red_and_never_counted_as_good(self):
        locks = {"Cargo.lock": lock_text(("rand", "0.10.5", SUM))}
        for index, why in (({}, "did not answer"), ({"rand": {}}, "has no such version"), ({"rand": {"0.10.4": {"yanked": False, "cksum": SUM}}}, "has no such version")):
            with mock.patch.dict("os.environ", {"GITHUB_ACTIONS": "true"}):
                rc, out, _ = self.run_guard(locks, checks=("yanked", "cksum"), index=index)
            self.assertEqual(rc, 1, out)
            self.assertIn(why, out)
            self.assertIn("yanked: ❌ 1 version(s) could not be looked up", out)
            self.assertIn("checksums: ❌ 1 version(s) could not be looked up", out)

    def test_a_lock_line_without_a_checksum_is_red(self):
        text = f'version = 4\n\n[[package]]\nname = "rand"\nversion = "0.10.5"\nsource = "{lg.CRATES_IO}"\n'
        rc, out, _ = self.run_guard({"Cargo.lock": text}, checks=("cksum",), index={"rand": {"0.10.5": {"yanked": False, "cksum": SUM}}})
        self.assertEqual(rc, 1, out)

    def test_a_lock_that_the_base_ref_does_not_have_is_checked_in_full(self):
        # --changed-only: the root lock did not change; the runtime lock is new at the base, so all of it is in scope.
        locks = {"Cargo.lock": lock_text(("rand", "0.10.5", SUM)), "runtime/Cargo.lock": lock_text(("candle-core", "0.11.1", OTHER_SUM))}

        def changed(base, path):
            return set() if Path(path).name == "Cargo.lock" and Path(path).parent.name != "runtime" else None

        with mock.patch.object(lg, "changed_versions", changed):
            rc, out, asked = self.run_guard(locks, extra=["--changed-only"])
        self.assertEqual(asked, [("candle-core", "0.11.1")])
        self.assertEqual(rc, 1, out)

    def test_the_lock_of_a_package_with_another_checksum_is_listed_twice(self):
        with tempfile.TemporaryDirectory() as d:
            a, b, c = Path(d) / "a.lock", Path(d) / "b.lock", Path(d) / "c.lock"
            a.write_text(lock_text(("rand", "0.10.5", SUM)), encoding="utf-8")
            b.write_text(lock_text(("rand", "0.10.5", SUM)), encoding="utf-8")
            c.write_text(lock_text(("rand", "0.10.5", OTHER_SUM)), encoding="utf-8")
            self.assertEqual(len(lg.merge_locks([a, b])), 1)
            self.assertEqual(len(lg.merge_locks([a, c])), 2)

    def test_the_vendor_check_sees_a_checksum_one_of_the_locks_disagrees_with(self):
        with tempfile.TemporaryDirectory() as d:
            vendor = Path(d) / "vendor"
            crate = vendor / "rand-0.10.5"
            crate.mkdir(parents=True)
            manifest = b'[package]\nname = "rand"\nversion = "0.10.5"\n'
            (crate / "Cargo.toml").write_bytes(manifest)
            (crate / ".cargo-checksum.json").write_text(
                json.dumps({"files": {"Cargo.toml": hashlib.sha256(manifest).hexdigest()}, "package": SUM}), encoding="utf-8")
            good = [{"name": "rand", "version": "0.10.5", "source": lg.CRATES_IO, "checksum": SUM}]
            bad = good + [{"name": "rand", "version": "0.10.5", "source": lg.CRATES_IO, "checksum": OTHER_SUM}]
            # the first lock agrees with the vendor tree, the second one does not: the check must not stop at the first
            self.assertEqual([p["kind"] for p in lg.verify_vendor(vendor, good)], [])
            self.assertEqual([p["kind"] for p in lg.verify_vendor(vendor, bad)], ["LOCK-MISMATCH"])
            # a crate of the lock that is not in the folder was read by no gate; one of this repository has no source and is not there
            more = good + [{"name": "evil", "version": "1.0.0", "source": lg.CRATES_IO, "checksum": SUM}, {"name": "ours", "version": "0.1.0", "source": None, "checksum": None}]
            self.assertEqual([(p["crate"], p["kind"]) for p in lg.verify_vendor(vendor, more)], [("evil 1.0.0", "NOT-VENDORED")])
            (Path(d) / "empty").mkdir()
            with self.assertRaisesRegex(SystemExit, "holds no crate"):
                lg.verify_vendor(Path(d) / "empty", good)

    def test_the_name_and_the_version_of_a_vendored_folder(self):
        """`toml-0.9.12+spec-1.1.0` was read as the crate `toml-0.9.12+spec` 1.1.0. The lock file has no such crate, so its checksum was compared with none."""
        for name, version in (("toml", "0.9.12+spec-1.1.0"), ("wasip2", "1.0.4+wasi-0.2.12"), ("md-5", "0.10.6"), ("a-1", "2.0.0-rc.1"), ("x", "1.0.0-1.2.3"),
                              ("zstd-sys", "2.0.16+zstd.1.5.7"), ("linux-raw-sys", "0.4.15"), ("esaxx_rs", "0.1.10")):
            with self.subTest(name), tempfile.TemporaryDirectory() as d:
                crate = Path(d) / f"{name}-{version}"
                crate.mkdir()
                (crate / ".cargo-checksum.json").write_text(json.dumps({"files": {}, "package": SUM}), encoding="utf-8")
                locked = {"name": name, "version": version, "source": lg.CRATES_IO, "checksum": SUM}
                self.assertEqual([(c.name, c.version) for c in lg.sc.walk_vendor(Path(d))], [(name, version)])
                self.assertEqual(lg.verify_vendor(Path(d), [locked]), [])
                self.assertEqual([p["kind"] for p in lg.verify_vendor(Path(d), [{**locked, "checksum": OTHER_SUM}])], ["LOCK-MISMATCH"])

    def test_list_locks_prints_the_locks_it_would_check(self):
        out = io.StringIO()
        with mock.patch.object(sys, "argv", ["lockfile_guard.py", "--list-locks", "--lock", "a/Cargo.lock", "--lock", "Cargo.lock"]), \
                contextlib.redirect_stdout(out):
            self.assertEqual(lg.main(), 0)
        self.assertEqual(out.getvalue().split(), ["a/Cargo.lock", "Cargo.lock"])


class TrackedLocks(unittest.TestCase):
    def git(self, root: Path, *args: str) -> None:
        subprocess.run(["git", *args], cwd=root, check=True, capture_output=True)

    def test_every_tracked_lock_is_listed_the_root_one_first_and_an_untracked_one_is_not(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            self.git(root, "init", "-q")
            for rel in ("Cargo.lock", "examples/runtime/Cargo.lock", "examples/other/Cargo.lock", "x/Cargo.toml"):
                (root / rel).parent.mkdir(parents=True, exist_ok=True)
                (root / rel).write_text("version = 4\n", encoding="utf-8")
            self.git(root, "add", "Cargo.lock", "examples/runtime/Cargo.lock", "x/Cargo.toml")
            self.assertEqual(sc.tracked_locks(root), [Path("Cargo.lock"), Path("examples/runtime/Cargo.lock")])

    def test_the_locks_of_the_storage_server_are_left_to_its_own_gates(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d)
            self.git(root, "init", "-q")
            for rel in ("Cargo.lock", "iso/Cargo.lock", "iso/fuzz/Cargo.lock", "apps/azctl/Cargo.lock", "apps/azctl2/Cargo.lock"):
                (root / rel).parent.mkdir(parents=True, exist_ok=True)
                (root / rel).write_text("version = 4\n", encoding="utf-8")
            self.git(root, "add", ".")
            self.assertEqual(sc.tracked_locks(root), [Path("Cargo.lock"), Path("apps/azctl2/Cargo.lock")])

    def test_what_leaves_these_locks_out_runs_the_gates_that_judge_them(self):
        for rel in (".github/actions/supply-chain-preflight/action.yml", "scripts/supply-chain/run_all.sh"):
            self.assertIn("iso/scripts/supply-chain/run_all.sh", (ROOT / rel).read_text(encoding="utf-8"), rel)
        self.assertIn("(cd iso && cargo vet --locked)", (ROOT / ".github/workflows/supply-chain.yml").read_text(encoding="utf-8"))
        for name in ("rust.yml", "advisories.yml"):
            self.assertRegex((ROOT / ".github/workflows" / name).read_text(encoding="utf-8"), r"(?m)^\s+(run: )?scripts/supply-chain/advisories\.sh\b", name)
        script = (ROOT / "scripts/supply-chain/advisories.sh").read_text(encoding="utf-8")
        folders = re.search(r'(?m)^for folder in (.*); do deny "\$folder/Cargo\.lock" "\$folder"; done$', script).group(1).split()
        self.assertEqual(sorted(folders), sorted(str(p.parent) for p in osv.every_lock(ROOT) if p.parts[0] == "iso"))

    def test_without_git_the_root_lock_is_the_only_one(self):
        with tempfile.TemporaryDirectory() as d:
            self.assertEqual(sc.tracked_locks(Path(d)), [Path("Cargo.lock")])

    def test_the_lock_of_the_runtime_library_is_tracked(self):
        # The runtime library of the on-device AI ships in the demo apps. Its lock is read by every gate only while git tracks it:
        # the exception in .gitignore, and a lock that was committed.
        if not (ROOT / ".git").exists():
            self.skipTest("not a git checkout")
        self.assertIn(RUNTIME_LOCK, sc.tracked_locks(ROOT))
        self.assertEqual(sc.tracked_locks(ROOT)[0], Path("Cargo.lock"))

    def test_every_gate_asks_for_the_tracked_locks_and_none_names_the_root_lock_alone(self):
        # The gates read every tracked lock because they ask git (`--list-locks`) and are called without --lock. A call that names the
        # root lock, or a loop that was written for one workspace, would leave the lock of the runtime library unread again.
        files = {rel: (ROOT / rel).read_text(encoding="utf-8") for rel in (
            ".github/actions/supply-chain-preflight/action.yml", ".github/workflows/supply-chain.yml",
            "scripts/supply-chain/run_all.sh", ".github/workflows/rust.yml")}
        for rel, text in files.items():
            self.assertIn("lockfile_guard.py --list-locks", text, rel)
            for call in re.findall(r"lockfile_guard\.py(?: \\\n|[^\n])*(?:\\\n(?:[^\n]*))*", text):
                self.assertNotIn(" --lock ", call, f"{rel}: a gate that names its lock reads one lock only: {call.strip()[:80]}")
        for rel in (".github/actions/supply-chain-preflight/action.yml", "scripts/supply-chain/run_all.sh"):
            self.assertRegex(files[rel], r"(?m)^\s*python3 scripts/supply-chain/vendor\.py ", f"{rel}: vendor.py writes the crates of every tracked lock")
        vendor = (ROOT / "scripts/supply-chain/vendor.py").read_text(encoding="utf-8")
        self.assertIn('"--list-locks"', vendor, "vendor.py asks git for the locks")
        self.assertIn('"--sync"', vendor, "vendor.py gives cargo vendor the other locks with --sync")
        self.assertIn("cargo vet --locked", files[".github/workflows/supply-chain.yml"])
        self.assertIn('(cd "$dir" && cargo vet --locked)', files[".github/workflows/supply-chain.yml"])
        self.assertIn('(cd "$(dirname "$lock")" && cargo vet --locked)', files["scripts/supply-chain/run_all.sh"])

    def test_the_runtime_lock_is_a_complete_lock_of_the_manifest(self):
        lock = lg.parse_lock(ROOT / RUNTIME_LOCK)
        names = {p["name"] for p in lock}
        manifest = (ROOT / RUNTIME_LOCK.parent / "Cargo.toml").read_text(encoding="utf-8")
        section = manifest.split("[dependencies]", 1)[1].split("\n[", 1)[0]
        for dep in re.findall(r"(?m)^([A-Za-z0-9_-]+)\s*=", section):
            self.assertIn(dep, names, f"{dep} is a dependency of the runtime crate and has no package in its lock")
        for p in lock:
            if p["source"] == lg.CRATES_IO:
                self.assertRegex(p["checksum"] or "", r"^[0-9a-f]{64}$", p["name"])
            else:
                self.assertIsNone(p["source"], f'{p["name"]} comes from a source that is not crates.io')

    def test_every_tracked_lock_is_covered_by_a_store_of_cargo_vet(self):
        # `cargo vet --locked` runs in the folder of every tracked lock and stops when that folder has no store. A crate that gets a
        # Cargo.lock of its own (a tool of the tool store, for example) therefore needs `cargo vet init` in the same commit.
        if not (ROOT / ".git").exists():
            self.skipTest("not a git checkout")
        peers = lambda text: sorted(re.findall(r"(?m)^\[imports\.([^\]]+)\]", text))
        trusted = peers((ROOT / "supply-chain" / "config.toml").read_text(encoding="utf-8"))
        for lock in sc.tracked_locks(ROOT):
            store = ROOT / lock.parent / "supply-chain"
            for name in ("config.toml", "audits.toml", "imports.lock"):
                self.assertTrue((store / name).is_file(), f"{store / name} is missing: `cargo vet --locked` needs the store of {lock}")
            # every store trusts the same peers as the store of the workspace
            self.assertEqual(peers((store / "config.toml").read_text(encoding="utf-8")), trusted, str(lock))


class MetadataOfSeveralWorkspaces(unittest.TestCase):
    def doc(self, pkgs, edges):
        return {"packages": [{"id": p, "name": p.split(" ")[0]} for p in pkgs],
                "resolve": {"nodes": [{"id": a, "deps": [{"pkg": b, "dep_kinds": [{"kind": k}]}]} for a, b, k in edges]}}

    def test_the_build_closure_walks_the_graphs_of_every_workspace(self):
        a = self.doc(["app 1", "cc 1"], [("app 1", "cc 1", "build")])
        b = self.doc(["rt 1", "pulp 1", "autocfg 1"], [("rt 1", "pulp 1", "build"), ("pulp 1", "autocfg 1", None)])
        merged = sc.merge_metadata([a, b])
        self.assertEqual(sc.build_dependency_closure(merged), {"cc", "pulp", "autocfg"})
        self.assertEqual(sc.build_dependency_closure(a), {"cc"})

    def test_a_crate_that_one_workspace_builds_with_a_build_dependency_keeps_it(self):
        a = self.doc(["rt 1", "pulp 1", "autocfg 1"], [("rt 1", "pulp 1", None)])
        b = self.doc(["rt 1", "pulp 1", "autocfg 1"], [("rt 1", "pulp 1", "build"), ("pulp 1", "autocfg 1", None)])
        self.assertEqual(sc.build_dependency_closure(sc.merge_metadata([a, b])), {"pulp", "autocfg"})
        self.assertEqual(sc.build_dependency_closure(sc.merge_metadata([b, a])), {"pulp", "autocfg"})
        self.assertEqual(sc.build_dependency_closure(a), set())

    def test_a_crate_both_workspaces_hold_is_one_package(self):
        a = self.doc(["serde 1"], [])
        self.assertEqual(len(sc.merge_metadata([a, a])["packages"]), 1)


class RefusedByName(unittest.TestCase):
    """The crates that deny.toml refuses by name, for example the two compilers of Wasmer that only its sponsors may use in production."""

    def test_a_lock_with_such_a_crate_is_red_whatever_is_checked(self):
        for name in ("wasmer-compiler-singlepass", "wasmer-compiler-llvm", "cabac"):
            text = f'version = 4\n\n[[package]]\nname = "{name}"\nversion = "7.6.0"\nsource = "git+https://example.org/wasmer?rev=1#1"\n'
            rc, out = Cooldown(self, text, None).run()
            self.assertEqual(rc, 1, out)
            self.assertIn(f"❌ {name} 7.6.0: ", out)

    def test_a_crate_of_another_name_passes(self):
        text = 'version = 4\n\n[[package]]\nname = "wasmer-compiler-cranelift"\nversion = "7.6.0"\nsource = "git+https://example.org/wasmer?rev=1#1"\n'
        rc, out = Cooldown(self, text, None).run()
        self.assertEqual(rc, 0, out)

    def test_no_lock_of_the_repository_has_one(self):
        refused = lg.refused_names(ROOT / "deny.toml")
        self.assertLessEqual({"wasmer-compiler-singlepass", "wasmer-compiler-llvm"}, set(refused))
        locks = subprocess.run(["git", "ls-files", "-z", "--", "Cargo.lock", "*/Cargo.lock"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
        names = [Path(name) for name in locks.split("\0") if name]
        self.assertIn(Path("Cargo.lock"), names)
        for name in names:
            # a checkout of a part of the repository has the other locks in git only
            text = ((ROOT / name).read_text(encoding="utf-8") if (ROOT / name).is_file()
                    else subprocess.run(["git", "show", f":{name}"], cwd=ROOT, capture_output=True, text=True, check=True).stdout)
            found = set(re.findall(r'(?m)^name = "(.+)"$', text)) & set(refused)
            self.assertEqual(found, set(), f"{name}: {[refused[crate] for crate in sorted(found)]}")

    def test_a_list_that_cannot_be_read_is_an_error(self):
        with tempfile.TemporaryDirectory() as d:
            path = Path(d) / "deny.toml"
            for text in ("[bans]\nallow = []\n", "[bans]\ndeny = [\n]\n", "[bans]\ndeny = [\n    \"cabac\",\n]\n",
                         "[advisories]\ndeny = [\n    { crate = \"a\", reason = \"b\" },\n]\n"):
                path.write_text(text, encoding="utf-8")
                with self.assertRaises(SystemExit):
                    lg.refused_names(path)


class HoldBackForALockOfItsOwn(unittest.TestCase):
    def test_a_lock_the_base_ref_does_not_have_holds_no_version(self):
        self.assertEqual(hby.base_versions("origin/no-such-ref-for-this-test", RUNTIME_LOCK), set())

    def test_the_young_versions_of_a_lock_are_read_from_that_lock(self):
        packages = [{"name": "candle-core", "version": "0.11.1", "source": lg.CRATES_IO, "checksum": SUM}]
        seen = []

        def parse(path):
            seen.append(Path(path))
            return packages

        with mock.patch.object(lg, "parse_lock", parse), mock.patch.object(lg, "changed_versions", lambda base, lock: None), \
                mock.patch.object(lg, "load_approved", lambda path: []), mock.patch.object(lg, "fetch_published", fake_published):
            young = hby.young_versions(14, "origin/master", set(), mock.Mock(), RUNTIME_LOCK)
        self.assertEqual(seen, [hby.ROOT / RUNTIME_LOCK])
        self.assertEqual([(n, v) for n, v, _ in young], [("candle-core", "0.11.1")])


if __name__ == "__main__":
    unittest.main()
