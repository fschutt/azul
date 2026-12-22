#!/usr/bin/env python3
"""Tests of lints.py that need no cargo: how a diagnostic is read (a site once however many units report it, only the crate's
own manifest, a stale #[expect] of a sweep lint apart from one of another lint, a config entry that names nothing), the
baseline (its format, a count above a row fails, the file may not rise above the committed one, `--write-baseline` never raises
one), the scratch crate of the self-test (the lines it expects are the lines of the violations and of the stale attributes),
and the configs themselves (every entry of iso/lints and iso has a reason and a planted case; iso/lints stays a
superset of iso/clippy.toml). The planted violations run through cargo in `lints.py --self-test`.

    python3 -m unittest scripts/test_lints.py        (from iso/)
"""
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lints as lt  # noqa: E402

MANIFEST = os.path.realpath("/work/crates/azinit/Cargo.toml")


def diag(code, message, line=10, col=5, level="warning", file="crates/azinit/src/x.rs", manifest=MANIFEST, text=None, hs=None, he=None):
    span = {"file_name": file, "line_start": line, "column_start": col, "is_primary": True}
    if text is not None:
        span["text"] = [{"text": text, "highlight_start": hs, "highlight_end": he}]
    return json.dumps(
        {"reason": "compiler-message", "manifest_path": manifest, "message": {"level": level, "message": message, "code": {"code": code} if code else None, "spans": [span]}}
    )


def artifact(kind="lib", test=False, manifest=MANIFEST):
    return json.dumps({"reason": "compiler-artifact", "manifest_path": manifest, "target": {"kind": [kind], "name": "x"}, "profile": {"test": test}})


def read(*lines, manifest=MANIFEST):
    f = lt.Findings()
    for ln in lines:
        lt.absorb(f, ln, manifest)
    return f


EXISTS = "use of a disallowed method `std::path::Path::exists`"


class Reading(unittest.TestCase):
    def test_a_site_reported_by_two_units_is_one_site(self):
        f = read(diag(lt.DISALLOWED, EXISTS), diag(lt.DISALLOWED, EXISTS), diag(lt.DISALLOWED, EXISTS, line=11))
        self.assertEqual(f.count("std::path::Path::exists"), 2)

    def test_the_entry_is_the_path_the_message_names_and_the_two_lints_are_their_own_entries(self):
        f = read(diag(lt.DISALLOWED, "use of a disallowed method `std::fs::rename`"), diag("clippy::todo", "`todo` should not be present in production code"), diag("clippy::unimplemented", "x"))
        self.assertEqual(sorted(f.sites), ["clippy::todo", "clippy::unimplemented", "std::fs::rename"])

    def test_a_message_of_another_shape_is_counted_not_dropped(self):
        f = read(diag(lt.DISALLOWED, "something clippy 2.0 says differently"))
        self.assertEqual(f.count(f"{lt.DISALLOWED} (unparsed)"), 1)

    def test_only_the_crates_own_manifest_counts(self):
        f = read(diag(lt.DISALLOWED, EXISTS, line=99, manifest="/work/crates/azlin-proto/Cargo.toml"), diag(lt.DISALLOWED, EXISTS))
        self.assertEqual(f.count("std::path::Path::exists"), 1)
        self.assertEqual([s.line for s in f.sites["std::path::Path::exists"]], [10], "the site of the other crate is not ours")

    def test_a_stale_expect_of_a_sweep_lint_is_stale_and_one_of_another_lint_is_a_note(self):
        stale = diag(lt.UNFULFILLED, "this lint expectation is unfulfilled", text='#[expect(clippy::disallowed_methods, reason = "X")]', hs=10, he=36)
        other = diag(lt.UNFULFILLED, "this lint expectation is unfulfilled", text="#[expect(clippy::too_many_arguments)]", hs=10, he=36)
        f = read(stale, other)
        self.assertEqual([lint for _, lint in f.stale], ["clippy::disallowed_methods"])
        self.assertEqual([lint for _, lint in f.other_stale], ["clippy::too_many_arguments"])

    def test_a_config_entry_that_names_nothing_is_found(self):
        f = read(diag(None, "`std::path::Path::exits` does not refer to a reachable function", file="lints/clippy.toml"))
        self.assertEqual(len(f.invalid), 1)

    def test_an_error_that_is_no_sweep_diagnostic_breaks_the_run_and_cargo_words_are_kept(self):
        f = read(diag("E0432", "unresolved import", level="error"), "   Checking azinit v0.1.0", "")
        self.assertEqual(len(f.broken), 1)
        self.assertEqual(f.plain, ["   Checking azinit v0.1.0"])

    def test_an_error_level_sweep_diagnostic_is_a_site_not_a_broken_run(self):
        # the -D line makes every sweep lint an error: the self-test reads those too
        f = read(diag(lt.DISALLOWED, EXISTS, level="error"))
        self.assertEqual((f.count("std::path::Path::exists"), f.broken), (1, []))


class Order(unittest.TestCase):
    """At -j 1 the order of one cargo's output says which sites ship: a unit's diagnostics, then its artifact line."""

    def stream(self, *lines):
        return read(*lines)

    def test_a_site_reported_by_a_lib_unit_ships_one_only_a_test_unit_reports_does_not(self):
        f = self.stream(
            diag(lt.DISALLOWED, EXISTS, line=1), artifact("lib", test=False),  # the lib
            diag(lt.DISALLOWED, EXISTS, line=2), artifact("bin", test=False),  # a bin
            diag(lt.DISALLOWED, EXISTS, line=1), diag(lt.DISALLOWED, EXISTS, line=3), artifact("lib", test=True),  # the lib's test build
            diag(lt.DISALLOWED, EXISTS, line=4), artifact("test", test=True),  # an integration test
            diag(lt.DISALLOWED, EXISTS, line=5), artifact("example", test=False),  # an example ships nowhere
            diag(lt.DISALLOWED, EXISTS, line=6), artifact("custom-build", test=False),  # a build script
        )
        self.assertEqual(sorted(s.line for s in f.sites["std::path::Path::exists"]), [1, 2, 3, 4, 5, 6])
        self.assertEqual(sorted(s.line for s in f.prod["std::path::Path::exists"]), [1, 2, 6])
        self.assertEqual((f.units, f.pending), (6, []))

    def test_a_dependency_unit_in_between_does_not_end_the_crates_unit(self):
        f = self.stream(
            diag(lt.DISALLOWED, EXISTS, line=1),
            artifact("lib", test=False, manifest="/work/crates/azlin-proto/Cargo.toml"),
            artifact("lib", test=False),
        )
        self.assertEqual([s.line for s in f.prod["std::path::Path::exists"]], [1])
        self.assertEqual(f.units, 1)

    def test_diagnostics_with_no_artifact_after_them_are_left_pending(self):
        f = self.stream(diag(lt.DISALLOWED, EXISTS, line=1), artifact("lib"), diag(lt.DISALLOWED, EXISTS, line=2))
        self.assertEqual(len(f.pending), 1, "the order cannot say: the run falls back to a second cargo")


BASE = {("azinit", "std::path::Path::exists"): (10, 6), ("azinit", "std::path::Path::is_dir"): (3, 3)}


class Baseline(unittest.TestCase):
    def test_a_baseline_round_trips_and_keeps_the_table_order(self):
        text = lt.render_baseline({("azctl", "std::path::Path::exists"): (5, 1), **BASE})
        self.assertEqual(lt.parse_baseline(text), {("azctl", "std::path::Path::exists"): (5, 1), **BASE})
        self.assertLess(text.index("\nazinit\t"), text.index("\nazctl\t"), "the crates stand in the order of CRATES")

    def test_the_baseline_names_the_platform_it_was_counted_on_and_a_run_elsewhere_is_not_run(self):
        text = lt.render_baseline(BASE, host="darwin")
        self.assertEqual(lt.baseline_host(text), "darwin")
        self.assertEqual(lt.parse_baseline(text), BASE, "the comment does not disturb the parser")
        self.assertIsNone(lt.baseline_host(lt.HEADER + "\n"))
        with tempfile.TemporaryDirectory() as d:
            other = Path(d, "baseline.tsv")
            other.write_text(lt.render_baseline(BASE, host="plan9"), encoding="utf-8")
            saved = (lt.BASELINE, lt.committed_baseline, lt.sweep)

            def no_cargo(*_a, **_k):
                raise AssertionError("the run started cargo on a baseline of another platform")

            lt.BASELINE, lt.committed_baseline, lt.sweep = other, lambda: (None, "none"), no_cargo
            try:
                with contextlib.redirect_stdout(io.StringIO()) as said:
                    rc = lt.main(["--crate", "azinit"])
                self.assertEqual(rc, 3, "counts of another platform are not comparable: not run, never ok")
                self.assertIn("counted on plan9", said.getvalue())
            finally:
                lt.BASELINE, lt.committed_baseline, lt.sweep = saved

    def test_a_zero_row_is_not_written(self):
        self.assertNotIn("\nazinit\t", lt.render_baseline({("azinit", "std::fs::copy"): (0, 0)}))

    def test_the_format_is_strict(self):
        head = lt.HEADER + "\n"
        for bad in (
            "azinit\tstd::fs::copy\t3\t1\n",  # no header
            head + "azinit\tstd::fs::copy\t3\n",  # three cells
            head + "nobody\tstd::fs::copy\t3\t1\n",  # no such crate
            head + "azinit\tstd::fs::copy\t03\t1\n",  # a leading zero
            head + "azinit\tstd::fs::copy\t0\t0\n",  # a zero row: absent is zero
            head + "azinit\tstd::fs::copy\t3\t4\n",  # prod above all
            head + "azinit\tstd::fs::copy\t3\t1\nazinit\tstd::fs::copy\t2\t1\n",  # twice
        ):
            with self.assertRaises(lt.Broken, msg=bad):
                lt.parse_baseline(bad)
        self.assertEqual(lt.parse_baseline("# only a comment\n" + head), {})

    def test_a_count_above_a_row_is_a_regression_below_it_is_lowerable_and_a_clean_crate_fails_at_its_first_site(self):
        v = lt.judge("azinit", {"std::path::Path::exists": (11, 6), "std::path::Path::is_dir": (2, 2)}, BASE)
        self.assertEqual(len(v.regressions), 1)
        self.assertIn("exists is 11", v.regressions[0].replace("std::path::Path::", ""))
        self.assertEqual(len(v.lowerable), 1)
        self.assertEqual(lt.judge("azinit", {"std::path::Path::exists": (10, 6), "std::path::Path::is_dir": (3, 3)}, BASE), lt.Verdict())
        v = lt.judge("azul-storage", {"std::fs::write": (1, 1)}, BASE)
        self.assertEqual(len(v.regressions), 1, "a crate with no row is at 0")

    def test_the_prod_part_is_judged_on_its_own(self):
        v = lt.judge("azinit", {"std::path::Path::exists": (9, 7), "std::path::Path::is_dir": (3, 3)}, BASE)
        self.assertEqual(len(v.regressions), 1, "the total fell but a site moved into the shipped code")

    def test_a_row_for_an_entry_the_run_no_longer_finds_is_lowerable(self):
        v = lt.judge("azinit", {}, BASE)
        self.assertEqual((len(v.regressions), len(v.lowerable)), (0, 2))

    def test_the_work_trees_baseline_may_not_rise_above_the_committed_one(self):
        raised = lt.raised_since(BASE, {("azinit", "std::path::Path::exists"): (11, 6)})
        self.assertEqual(len(raised), 1)
        self.assertTrue(raised[0].startswith("ROSE azinit"), raised)
        self.assertEqual(len(lt.raised_since(BASE, {("azinit", "std::path::Path::exists"): (10, 7)})), 1)
        new = lt.raised_since(BASE, {("azctl", "std::path::Path::exists"): (1, 1)})
        self.assertTrue(new[0].startswith("NEW ROW azctl"), new)
        self.assertEqual(lt.raised_since(BASE, {("azctl", "std::path::Path::exists"): (1, 1)}, allow_new=["azctl"]), [])
        self.assertEqual(lt.raised_since(BASE, {("azinit", "std::path::Path::exists"): (4, 2)}), [], "a fall is fine")

    def test_allow_new_stands_only_for_a_crate_that_has_no_row_at_the_reference(self):
        # X-DELTA-STRUCT4-8: the flag raised any crate, so a lane that added three sites could write them into the table
        self.assertTrue(lt.may_enter(BASE, "azctl"), "azctl has no row: it may enter")
        self.assertFalse(lt.may_enter(BASE, "azinit"), "azinit has rows: no flag raises it")
        self.assertTrue(lt.may_enter(None, "azinit"), "no reference: nothing to raise")
        raised = lt.raised_since(BASE, {("azinit", "std::path::Path::exists"): (14, 9), ("azinit", "std::path::Path::is_dir"): (3, 3)}, allow_new=["azinit"])
        self.assertEqual(len(raised), 1, raised)
        self.assertTrue(raised[0].startswith("ROSE azinit"), "the flag does not cover a crate that has rows: " + raised[0])
        new_row = lt.raised_since(BASE, {**BASE, ("azinit", "std::fs::copy"): (1, 1)}, allow_new=["azinit"])
        self.assertEqual(len(new_row), 1, new_row)
        self.assertTrue(new_row[0].startswith("NEW ROW azinit"), new_row)
        refused = lt.allow_new_problems(BASE, ["azinit", "azctl"], "HEAD")
        self.assertEqual(len(refused), 1, refused)
        self.assertIn("--allow-new azinit is refused", refused[0])
        self.assertIn("HEAD already has 2 row(s) for azinit", refused[0])
        self.assertEqual(lt.allow_new_problems(None, ["azinit"], "none"), [])

    def test_write_baseline_lowers_the_crates_that_ran_and_never_raises_or_adds(self):
        counts = {"azinit": {"std::path::Path::exists": (8, 5)}}
        new = lt.lowered(BASE, counts)
        self.assertEqual(new, {("azinit", "std::path::Path::exists"): (8, 5)}, "the entry that fell to zero is gone")
        with self.assertRaises(lt.Broken):
            lt.lowered(BASE, {"azinit": {"std::path::Path::exists": (11, 6)}})
        with self.assertRaises(lt.Broken):
            lt.lowered(BASE, {"azctl": {"std::fs::copy": (1, 1)}})
        self.assertEqual(lt.lowered(BASE, {"azctl": {"std::fs::copy": (1, 1)}}, entering=["azctl"])[("azctl", "std::fs::copy")], (1, 1))
        other = {("azctl", "std::fs::copy"): (4, 4)}
        self.assertEqual(lt.lowered({**BASE, **other}, counts)[("azctl", "std::fs::copy")], (4, 4), "a crate that did not run keeps its rows")


class Scratch(unittest.TestCase):
    PATHS = ["std::path::Path::exists", "std::fs::copy", "clippy::todo"]

    def test_the_expected_lines_are_the_violations_and_the_stale_attributes(self):
        s = lt.scratch_source(self.PATHS, True)
        lines = s.source.splitlines()
        for line, what in s.expected:
            text = lines[line - 1]
            if what == lt.UNFULFILLED:
                self.assertTrue(text.startswith("#[expect("), text)
                self.assertTrue(lines[line].startswith("pub fn stale_"), "nothing sits under a stale #[expect]")
            else:
                self.assertIn("violates_", text)
                self.assertFalse(lines[line - 2].startswith("#[expect("), "a violation has no #[expect] above it")
        self.assertEqual(len(s.expected), 2 * len(self.PATHS))

    def test_every_excused_function_has_its_expect_directly_above_it(self):
        lines = lt.scratch_source(self.PATHS, True).source.splitlines()
        excused = [i for i, ln in enumerate(lines) if ln.startswith("pub fn excused_")]
        self.assertEqual(len(excused), len(self.PATHS))
        for i in excused:
            self.assertTrue(lines[i - 1].startswith("#[expect("), lines[i - 1])

    def test_the_clean_crate_holds_only_excused_functions(self):
        s = lt.scratch_source(self.PATHS, False)
        self.assertEqual(s.expected, set())
        self.assertNotIn("violates_", s.source)
        self.assertNotIn("stale_", s.source)

    def test_a_stub_is_named_when_an_entry_needs_one(self):
        self.assertEqual(lt.scratch_source(["reqwest::Client::new", "azlin_proto::units::UnixSecs::on"], True).stubs, {"reqwest", "azlin_proto"})
        self.assertEqual(lt.scratch_source(self.PATHS, True).stubs, set())

    def test_a_case_is_one_line_and_names_its_function(self):
        for path, case in lt.CASES.items():
            self.assertNotIn("\n", case.code, path)
            self.assertIn("{n}", case.code, path)


class TestAllow(unittest.TestCase):
    """The scratch crates of the test-target allowance (ARCH30-3): the lines they expect are the violations."""

    def test_the_crate_with_the_allowance_expects_the_production_call_alone_and_the_one_without_expects_both(self):
        with_allow = lt.test_allow_source(True)
        self.assertEqual(with_allow.expected, {(2, "std::path::Path::exists")})
        self.assertTrue(with_allow.source.splitlines()[0].startswith("#![cfg_attr(test, allow(clippy::disallowed_methods"))
        without = lt.test_allow_source(False)
        self.assertEqual(without.expected, {(1, "std::path::Path::exists"), (5, "std::path::Path::is_dir")})
        for sc in (with_allow, without):
            lines = sc.source.splitlines()
            for line, entry in sc.expected:
                call = "exists()" if entry.endswith("exists") else "is_dir()"
                self.assertIn(call, lines[line - 1], (line, entry))


class Configs(unittest.TestCase):
    def conf(self, text):
        d = tempfile.TemporaryDirectory()
        self.addCleanup(d.cleanup)
        Path(d.name, "clippy.toml").write_text(text, encoding="utf-8")
        return Path(d.name)

    def test_an_entry_with_no_reason_twice_or_without_a_planted_case_is_a_problem(self):
        p = lt.config_problems(self.conf('disallowed-methods = [\n  { path = "std::fs::copy", reason = "" },\n  { path = "std::fs::copy", reason = "x" },\n  { path = "std::fs::nothing", reason = "x" },\n]\n'))
        self.assertEqual(len(p), 3, p)
        self.assertIn("no reason", p[0])
        self.assertIn("twice", p[1])
        self.assertIn("no planted case", p[2])

    def test_every_entry_of_the_real_configs_has_a_reason_and_a_planted_case(self):
        for d in (lt.ISO / "lints", lt.ISO):
            self.assertEqual(lt.config_problems(d), [], str(d))

    def test_the_lint_runs_config_stays_a_superset_of_the_one_cargo_clippy_reads(self):
        normal = {e["path"] for e in lt.config_entries(lt.ISO)}
        sweep = {e["path"] for e in lt.config_entries(lt.ISO / "lints")}
        self.assertEqual(normal - sweep, set())

    def test_the_sweep_entries_the_brief_names_are_in_the_configs(self):
        iso = {e["path"] for e in lt.config_entries(lt.ISO / "lints")}
        for p in ("std::path::Path::exists", "std::path::Path::is_file", "std::path::Path::is_dir", "azlin_proto::units::UnixSecs::on"):
            self.assertIn(p, iso)
        self.assertEqual(lt.AZUL_ONLY - iso, set())

    def test_a_raw_file_verb_counts_in_an_azul_crate_and_not_in_an_iso_one(self):
        f = lt.Findings(sites={"std::fs::write": {lt.Site("a.rs", 1, 1)}, "std::path::Path::exists": {lt.Site("a.rs", 2, 1)}})
        iso, azul = lt.CRATES[0], lt.AZUL_CRATES_PENDING[0]
        self.assertEqual(lt.Result(iso, 0.0, f).counts(), {"std::path::Path::exists": (1, 0)})
        self.assertEqual(lt.Result(azul, 0.0, f).counts(), {"std::fs::write": (1, 0), "std::path::Path::exists": (1, 0)})

    def test_the_committed_baseline_parses_and_names_known_crates(self):
        if lt.BASELINE.exists():
            lt.parse_baseline(lt.BASELINE.read_text(encoding="utf-8"))


class Wiring(unittest.TestCase):
    """main() end to end with a cargo that answers from a script: how the two runs, the report, the baseline and the exit
    status fit together (the planted violations through the real cargo are `lints.py --self-test`)."""

    MANIFEST = str(lt.ISO / "crates" / "azlin-proto" / "Cargo.toml")

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.dir = Path(self.tmp.name)
        self.saved = (lt.BASELINE, lt.committed_baseline, os.environ["PATH"])
        lt.committed_baseline = lambda: (None, "none")
        lt.BASELINE = self.dir / "baseline.tsv"
        self.addCleanup(self.restore)
        self.cargo(["a test that did not say what cargo answers must never reach the real one"], [], rc=99)

    def restore(self):
        lt.BASELINE, lt.committed_baseline, os.environ["PATH"] = self.saved

    def cargo(self, every, prod, rc=0):
        """A `cargo` first on PATH: metadata says azlin-proto has a lib; `clippy --all-targets` prints `every`, the lib run `prod`."""
        script = self.dir / "bin" / "cargo"
        script.parent.mkdir(exist_ok=True)
        script.write_text(
            f"#!{sys.executable}\nimport sys\na = sys.argv[1:]\nopen({str(self.dir / 'calls.log')!r}, 'a').write(' '.join(a) + '\\n')\n"
            "if a[:1] == ['metadata']:\n    print('{\"packages\":[{\"name\":\"azlin-proto\",\"targets\":[{\"kind\":[\"lib\"]}]}]}')\n    sys.exit(0)\n"
            f"for line in ({every!r} if '--all-targets' in a else {prod!r}):\n    print(line)\n"
            f"sys.exit({rc})\n",
            encoding="utf-8",
        )
        script.chmod(0o755)
        os.environ["PATH"] = f"{script.parent}{os.pathsep}{self.saved[2]}"

    def site(self, line, entry="std::path::Path::exists", **kw):
        return diag(lt.DISALLOWED, f"use of a disallowed method `{entry}`", line=line, manifest=self.MANIFEST, **kw)

    def run_main(self, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = lt.main(["--crate", "azlin-proto", *args])
        return rc, out.getvalue()

    def baseline(self, a, p, host=lt.HOST):
        lt.BASELINE.write_text(lt.render_baseline({("azlin-proto", "std::path::Path::exists"): (a, p)}, host=host), encoding="utf-8")

    def test_a_crate_at_its_baseline_passes_and_says_how_many_of_its_sites_ship(self):
        self.cargo([self.site(1), self.site(2), self.site(3)], [self.site(1), self.site(2)])
        self.baseline(3, 2)
        rc, out = self.run_main()
        self.assertEqual(rc, 0, out)
        self.assertIn("3 (lib and bin   2)", out)
        self.assertIn("at the baseline", out)

    def clippy_calls(self):
        log = self.dir / "calls.log"
        return [ln for ln in log.read_text().splitlines() if ln.startswith("clippy")] if log.exists() else []

    def test_at_j1_one_cargo_says_which_sites_ship_and_at_j2_a_second_one_does(self):
        stream = [self.site(1), artifact("lib", manifest=self.MANIFEST), self.site(1), self.site(2), artifact("lib", test=True, manifest=self.MANIFEST)]
        self.cargo(stream, [self.site(1)])
        self.baseline(2, 1)
        rc, out = self.run_main("--jobs", "1")
        self.assertEqual(rc, 0, out)
        self.assertEqual(len(self.clippy_calls()), 1, self.clippy_calls())
        self.assertIn("by the order of one cargo (-j 1)", out)
        self.assertIn("2 (lib and bin   1)", out)
        (self.dir / "calls.log").unlink()
        rc, out = self.run_main("--jobs", "2")
        self.assertEqual(rc, 0, out)
        self.assertEqual(len(self.clippy_calls()), 2, "the second cargo reads the lib and bin targets")
        self.assertIn("by a second cargo", out)

    def test_at_j1_a_stream_the_order_cannot_read_falls_back_to_the_second_cargo(self):
        self.cargo([self.site(1)], [self.site(1)])  # no artifact line at all
        self.baseline(1, 1)
        rc, out = self.run_main("--jobs", "1")
        self.assertEqual(rc, 0, out)
        self.assertEqual(len(self.clippy_calls()), 2)

    def test_at_j1_a_site_after_the_last_artifact_line_is_not_read_by_the_order(self):
        self.cargo([self.site(1), artifact("lib", manifest=self.MANIFEST), self.site(2)], [self.site(1)])
        self.baseline(2, 1)
        rc, out = self.run_main("--jobs", "1")
        self.assertEqual(rc, 0, out)
        self.assertEqual(len(self.clippy_calls()), 2, "a unit that never finished leaves its sites pending: ask a second cargo")

    def test_a_site_above_the_baseline_fails_and_names_every_site_of_that_entry(self):
        self.cargo([self.site(1), self.site(2), self.site(3)], [self.site(1)])
        self.baseline(2, 1)
        rc, out = self.run_main()
        self.assertEqual(rc, 1, out)
        self.assertIn("azlin-proto: std::path::Path::exists is 3", out)
        self.assertEqual(out.count("iso/crates/azinit/src/x.rs:"), 3, "the three sites, file and line")

    def test_a_site_moving_into_the_shipped_code_fails_although_the_total_fell(self):
        self.cargo([self.site(1), self.site(2)], [self.site(1), self.site(2)])
        self.baseline(3, 1)
        rc, out = self.run_main()
        self.assertEqual(rc, 1, out)

    def test_a_clean_crate_with_no_baseline_row_fails_at_its_first_site_and_passes_without_one(self):
        lt.BASELINE.write_text(lt.render_baseline({}), encoding="utf-8")
        self.cargo([self.site(1)], [self.site(1)])
        self.assertEqual(self.run_main()[0], 1)
        self.cargo([], [])
        rc, out = self.run_main()
        self.assertEqual(rc, 0, out)
        self.assertIn("clean", out)

    def test_a_stale_expect_of_a_sweep_lint_fails_at_any_count(self):
        stale = diag(lt.UNFULFILLED, "this lint expectation is unfulfilled", manifest=self.MANIFEST, text='#[expect(clippy::disallowed_methods, reason = "X")]', hs=10, he=36)
        self.cargo([stale], [])
        lt.BASELINE.write_text(lt.render_baseline({}), encoding="utf-8")
        rc, out = self.run_main()
        self.assertEqual(rc, 1, out)
        self.assertIn("unfulfilled_lint_expectations", out)

    def test_a_config_entry_that_names_nothing_fails_the_run(self):
        self.cargo([diag(None, "`std::path::Path::exits` does not refer to a reachable function", manifest=self.MANIFEST, file="lints/clippy.toml")], [])
        lt.BASELINE.write_text(lt.render_baseline({}), encoding="utf-8")
        rc, out = self.run_main()
        self.assertEqual(rc, 1, out)
        self.assertIn("names nothing", out)

    def test_a_cargo_that_fails_is_a_failed_run_never_a_clean_one(self):
        self.cargo(["error: could not compile `azlin-proto`"], [], rc=101)
        lt.BASELINE.write_text(lt.render_baseline({}), encoding="utf-8")
        rc, out = self.run_main()
        self.assertEqual(rc, 1, out)
        self.assertIn("did not complete", out)

    def test_a_build_error_in_the_crate_is_a_failed_run_even_when_cargo_says_success(self):
        self.cargo([diag("E0432", "unresolved import", level="error", manifest=self.MANIFEST)], [])
        lt.BASELINE.write_text(lt.render_baseline({}), encoding="utf-8")
        self.assertEqual(self.run_main()[0], 1)

    def test_write_baseline_lowers_the_row_that_fell_and_never_raises_one(self):
        self.baseline(5, 3)
        self.cargo([self.site(1), self.site(2)], [self.site(1)])
        rc, out = self.run_main("--write-baseline")
        self.assertEqual(rc, 0, out)
        self.assertEqual(lt.parse_baseline(lt.BASELINE.read_text(encoding="utf-8")), {("azlin-proto", "std::path::Path::exists"): (2, 1)})
        self.cargo([self.site(n) for n in range(1, 5)], [self.site(1)])
        rc, out = self.run_main("--write-baseline")
        self.assertEqual(rc, 1, out)
        self.assertEqual(lt.parse_baseline(lt.BASELINE.read_text(encoding="utf-8")), {("azlin-proto", "std::path::Path::exists"): (2, 1)}, "a refused write leaves the file")

    def test_a_crate_enters_the_table_with_write_baseline_and_allow_new_and_only_so(self):
        self.cargo([self.site(1), self.site(2)], [self.site(1)])
        rc, out = self.run_main("--write-baseline")
        self.assertEqual(rc, 1, "no row yet: two sites are above 0, and nothing is written")
        self.assertFalse(lt.BASELINE.exists())
        rc, out = self.run_main("--write-baseline", "--allow-new", "azlin-proto")
        self.assertEqual(rc, 0, out)
        self.assertEqual(lt.parse_baseline(lt.BASELINE.read_text(encoding="utf-8")), {("azlin-proto", "std::path::Path::exists"): (2, 1)})
        self.assertEqual(lt.baseline_host(lt.BASELINE.read_text(encoding="utf-8")), lt.HOST)
        self.assertEqual(self.run_main()[0], 0, "and the next run is at its baseline")

    def test_a_row_above_the_code_is_a_note_and_a_finding_under_gate_slack_fail(self):
        self.baseline(5, 3)
        self.cargo([self.site(1)], [self.site(1)])
        rc, out = self.run_main()
        self.assertEqual(rc, 0, out)
        self.assertIn("lower the baseline", out)
        os.environ["GATE_SLACK"] = "fail"
        self.addCleanup(os.environ.pop, "GATE_SLACK", None)
        self.assertEqual(self.run_main()[0], 1)

    def test_a_baseline_raised_above_the_committed_one_fails_even_when_the_code_agrees(self):
        self.baseline(3, 1)
        lt.committed_baseline = lambda: ({("azlin-proto", "std::path::Path::exists"): (2, 1)}, "HEAD")
        self.cargo([self.site(1), self.site(2), self.site(3)], [self.site(1)])
        rc, out = self.run_main()
        self.assertEqual(rc, 1, out)
        self.assertIn("ROSE azlin-proto", out)

    def test_an_azul_crate_with_no_checkout_is_not_run_never_ok(self):
        # the six azul crates are not in CRATES until ARCH30-3C (X-DELTA-STRUCT4-9); the machinery for one is, and is tried here with one entered
        saved = (lt.CRATES, lt.CRATE_NAMES)
        lt.CRATES = lt.CRATES + lt.AZUL_CRATES_PENDING[:1]
        lt.CRATE_NAMES = [c.name for c in lt.CRATES]
        self.addCleanup(lambda: (setattr(lt, "CRATES", saved[0]), setattr(lt, "CRATE_NAMES", saved[1])))
        lt.BASELINE.write_text(lt.render_baseline({}), encoding="utf-8")
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = lt.main(["--crate", "azul-storage", "--azul", str(self.dir / "no-azul")])
        self.assertEqual(rc, 3, out.getvalue())
        self.assertIn("[not run] azul-storage", out.getvalue())

    def test_an_azul_crate_that_has_not_been_swept_is_no_crate_of_the_run_and_the_message_says_why(self):
        # a run used to fail each of the six at its first site: a row that is absent is 0 (red by construction)
        for c in lt.AZUL_CRATES_PENDING:
            self.assertNotIn(c.name, lt.CRATE_NAMES)
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            rc = lt.main(["--crate", "azul-storage"])
        self.assertEqual(rc, 2)
        self.assertIn("ARCH30-3C", err.getvalue())
        self.assertEqual(self.clippy_calls(), [], "no cargo was started for a crate the run does not hold")
        with self.assertRaises(lt.Broken):
            lt.parse_baseline(lt.HEADER + "\nazul-storage\tstd::fs::write\t3\t1\n")

    def test_allow_new_cannot_raise_a_crate_that_has_rows_a_planted_raise_fails_and_the_file_stays(self):
        # the work tree's row is 5 where the reference says 2: the flag the lane writes beside it does not make that fit
        lt.committed_baseline = lambda: ({("azlin-proto", "std::path::Path::exists"): (2, 1)}, "HEAD")
        self.baseline(5, 3)
        self.cargo([self.site(n) for n in range(1, 6)], [self.site(n) for n in range(1, 4)])
        rc, out = self.run_main("--allow-new", "azlin-proto")
        self.assertEqual(rc, 1, out)
        self.assertIn("ROSE azlin-proto", out)
        self.assertIn("--allow-new azlin-proto is refused", out)
        before = lt.BASELINE.read_text(encoding="utf-8")
        rc, out = self.run_main("--write-baseline", "--allow-new", "azlin-proto")
        self.assertEqual(rc, 1, out)
        self.assertIn("is refused", out)
        self.assertEqual(lt.BASELINE.read_text(encoding="utf-8"), before, "a refused write leaves the file")

    def test_a_crate_that_has_no_row_at_the_reference_enters_with_allow_new_beside_a_reference_that_exists(self):
        lt.committed_baseline = lambda: ({("azlin-token", "std::path::Path::exists"): (3, 1)}, "gates-green-2026-11-13")
        self.cargo([self.site(1), self.site(2)], [self.site(1)])
        rc, out = self.run_main("--write-baseline", "--allow-new", "azlin-proto")
        self.assertEqual(rc, 0, out)
        self.assertEqual(lt.parse_baseline(lt.BASELINE.read_text(encoding="utf-8")), {("azlin-proto", "std::path::Path::exists"): (2, 1)})
        self.assertEqual(self.run_main("--allow-new", "azlin-proto")[0], 0, "and the ratchet lets the entered crate stand")

    def test_a_run_says_when_the_reference_is_head_and_why_no_tag(self):
        lt.committed_baseline = lambda: ({("azlin-proto", "std::path::Path::exists"): (5, 3)}, "HEAD")
        saved = lt.git
        lt.git = lambda *a: (0, "gates-green-2026-11-11\n", "")
        self.addCleanup(setattr, lt, "git", saved)
        self.baseline(5, 3)
        self.cargo([self.site(n) for n in range(1, 6)], [self.site(n) for n in range(1, 4)])
        rc, out = self.run_main()
        self.assertEqual(rc, 0, out)
        self.assertIn("compared with HEAD, not with a green tag", out)
        self.assertIn("gates-green-2026-11-11", out)
        self.assertIn("older than the file", out)
        lt.git = lambda *a: (0, "", "")
        self.assertIn("no gates-green-<date> tag exists yet", self.run_main()[1])
        lt.committed_baseline = lambda: ({("azlin-proto", "std::path::Path::exists"): (5, 3)}, "gates-green-2026-11-13")
        self.assertNotIn("compared with HEAD", self.run_main()[1], "a tag that holds the file is the reference and needs no note")

    def ratchet(self, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            rc = lt.main(["--ratchet", *args])
        return rc, out.getvalue()

    def test_the_ratchet_starts_no_cargo_and_a_row_above_the_reference_fails_it(self):
        lt.committed_baseline = lambda: ({("azlin-proto", "std::path::Path::exists"): (2, 1)}, "gates-green-2026-11-13")
        self.baseline(2, 1)
        rc, out = self.ratchet()
        self.assertEqual(rc, 0, out)
        self.assertIn("against gates-green-2026-11-13", out)
        self.baseline(3, 1)  # a hand edit up
        rc, out = self.ratchet()
        self.assertEqual(rc, 1, out)
        self.assertIn("ROSE azlin-proto", out)
        self.baseline(1, 1)  # a fall is fine
        self.assertEqual(self.ratchet()[0], 0)
        rc, out = self.ratchet("--allow-new", "azlin-proto")
        self.assertEqual(rc, 1, "the flag does not cover a crate that has rows at the reference")
        self.assertIn("is refused", out)
        self.assertEqual(self.clippy_calls(), [], "the ratchet ran cargo")
        self.assertFalse((self.dir / "calls.log").exists(), "the ratchet ran cargo (even a metadata call)")

    def test_the_ratchet_says_what_it_could_not_compare_and_a_malformed_baseline_fails_it(self):
        lt.committed_baseline = lambda: (None, "iso/lints/baseline.tsv is new since gates-green-2026-11-11 and HEAD")
        self.baseline(2, 1)
        rc, out = self.ratchet()
        self.assertEqual(rc, 0, out)
        self.assertIn("nothing to compare the baseline's rises with", out)
        lt.BASELINE.write_text("azlin-proto\tstd::path::Path::exists\t2\t1\n", encoding="utf-8")  # no header
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            rc, _ = self.ratchet()
        self.assertEqual(rc, 1)
        self.assertIn("header", err.getvalue())


class Committed(unittest.TestCase):
    """The committed baseline the work tree's may not rise above: "none" only where git says there is none."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.saved = lt.ROOT
        lt.ROOT = self.root
        self.addCleanup(setattr, lt, "ROOT", self.saved)

    def git(self, *args):
        import subprocess

        subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-C", str(self.root), *args], check=True, capture_output=True)

    def test_a_tree_that_is_no_work_tree_has_nothing_to_compare_with_and_says_so(self):
        rows, why = lt.committed_baseline()
        self.assertIsNone(rows)
        self.assertIn("not a git work tree", why)

    def test_a_file_that_is_not_in_the_tree_of_the_ref_is_new_and_one_that_is_there_is_read(self):
        self.git("init", "-q", ".")
        (self.root / "x").write_text("x")
        self.git("add", "x")
        self.git("commit", "-q", "-m", "x")
        rows, why = lt.committed_baseline()
        self.assertIsNone(rows)
        self.assertIn("is new since HEAD", why)
        (self.root / "iso" / "lints").mkdir(parents=True)
        (self.root / "iso" / "lints" / "baseline.tsv").write_text(lt.render_baseline(BASE), encoding="utf-8")
        self.git("add", "iso/lints/baseline.tsv")
        self.git("commit", "-q", "-m", "baseline")
        rows, ref = lt.committed_baseline()
        self.assertEqual((rows, ref), (BASE, "HEAD"))
        self.git("tag", "gates-green-2026-01-01")
        (self.root / "iso" / "lints" / "baseline.tsv").write_text(lt.render_baseline({}), encoding="utf-8")
        self.git("commit", "-q", "-a", "-m", "lowered")
        rows, ref = lt.committed_baseline()
        self.assertEqual((rows, ref), (BASE, "gates-green-2026-01-01"), "the newest green tag is the reference, not HEAD")

    def test_a_green_tag_made_before_the_file_existed_falls_back_to_head(self):
        self.git("init", "-q", ".")
        (self.root / "x").write_text("x")
        self.git("add", "x")
        self.git("commit", "-q", "-m", "x")
        self.git("tag", "gates-green-2026-01-01")  # a green run before iso/lints/baseline.tsv was made
        rows, why = lt.committed_baseline()
        self.assertIsNone(rows)
        self.assertIn("gates-green-2026-01-01 and HEAD", why)
        (self.root / "iso" / "lints").mkdir(parents=True)
        (self.root / "iso" / "lints" / "baseline.tsv").write_text(lt.render_baseline(BASE), encoding="utf-8")
        self.git("add", "iso/lints/baseline.tsv")
        self.git("commit", "-q", "-m", "baseline")
        rows, ref = lt.committed_baseline()
        self.assertEqual((rows, ref), (BASE, "HEAD"), "the tag has no such file: the last commit is the ratchet until the next green tag")

    def test_a_planted_raise_in_the_work_tree_fails_the_ratchet_against_a_real_repository_and_says_it_is_head(self):
        # X-DELTA-STRUCT4-8, through real git: the committed file is the reference, a row edited up is caught, a fall is fine
        self.git("init", "-q", ".")
        (self.root / "iso" / "lints").mkdir(parents=True)
        path = self.root / "iso" / "lints" / "baseline.tsv"
        path.write_text(lt.render_baseline(BASE), encoding="utf-8")
        self.git("add", "iso/lints/baseline.tsv")
        self.git("commit", "-q", "-m", "baseline")
        saved = lt.BASELINE
        lt.BASELINE = path
        self.addCleanup(setattr, lt, "BASELINE", saved)

        def run():
            out = io.StringIO()
            return lt.ratchet([], out), out.getvalue()

        rc, out = run()
        self.assertEqual(rc, 0, out)
        self.assertIn("against HEAD", out)
        self.assertIn("compared with HEAD, not with a green tag: no gates-green-<date> tag exists yet", out)
        path.write_text(lt.render_baseline({("azinit", "std::path::Path::exists"): (12, 6), ("azinit", "std::path::Path::is_dir"): (3, 3)}), encoding="utf-8")
        rc, out = run()
        self.assertEqual(rc, 1, out)
        self.assertIn("ROSE azinit std::path::Path::exists: 10 (6) -> 12 (6)", out)
        path.write_text(lt.render_baseline({("azinit", "std::path::Path::exists"): (8, 5), ("azinit", "std::path::Path::is_dir"): (3, 3)}), encoding="utf-8")
        self.assertEqual(run()[0], 0, "a fall is fine")
        # a tag that holds the file is the reference from then on, and the HEAD note goes
        self.git("tag", "gates-green-2026-01-01")
        path.write_text(lt.render_baseline({("azinit", "std::path::Path::exists"): (8, 5), ("azinit", "std::path::Path::is_dir"): (3, 3)}), encoding="utf-8")
        self.git("commit", "-q", "-a", "-m", "lowered")
        rc, out = run()
        self.assertEqual(rc, 0, out)
        self.assertIn("against gates-green-2026-01-01", out)
        self.assertNotIn("compared with HEAD", out)
        # a commit that raised a row is no ratchet against HEAD but is against the tag
        path.write_text(lt.render_baseline({("azinit", "std::path::Path::exists"): (12, 6), ("azinit", "std::path::Path::is_dir"): (3, 3)}), encoding="utf-8")
        self.git("commit", "-q", "-a", "-m", "raised")
        rc, out = run()
        self.assertEqual(rc, 1, "the tag, not HEAD, is the reference: the raise of the last commit is seen")
        self.assertIn("ROSE azinit", out)

    def test_a_git_that_fails_is_a_failed_run_never_nothing_to_compare_with(self):
        (self.root / ".git").write_text(f"gitdir: {self.root / 'nowhere'}\n")  # a `.git` file that names nothing
        with self.assertRaises(lt.Broken):
            lt.committed_baseline()


class CiLocal(unittest.TestCase):
    """What `ci-local.sh` runs (X-DELTA-STRUCT4-8): the ratchet under --tests with no cargo, and a row above the code a finding under --lints."""

    def setUp(self):
        self.sh = (lt.HERE / "ci-local.sh").read_text(encoding="utf-8")

    def test_the_tests_block_runs_the_lints_ratchet_and_lints_own_tests_beside_the_gates_ratchet(self):
        guard = self.sh.rfind('if [ "$tests" = 1 ]; then', 0, self.sh.index("python3 scripts/gates_ratchet.py"))
        self.assertNotEqual(guard, -1)
        ratchet = self.sh.index("python3 scripts/lints.py --ratchet")
        self.assertGreater(ratchet, guard)
        self.assertNotIn("\nfi\n", self.sh[guard:ratchet], "the lints ratchet is outside the --tests block")
        self.assertIn("python3 -m unittest scripts/test_lints.py", self.sh[guard:ratchet])
        self.assertIn("--allow-new-lints", self.sh)
        self.assertNotIn("cargo", self.sh[ratchet : ratchet + 80], "the ratchet is the cheap run: no cargo")

    def test_a_baseline_row_above_the_code_is_a_finding_under_lints_too(self):
        call = self.sh.index('GATE_SLACK="${GATE_SLACK:-fail}" python3 scripts/lints.py')
        block = self.sh.rfind('if [ "$lints" = 1 ]; then', 0, call)
        self.assertNotEqual(block, -1, "the GATE_SLACK=fail call is not in the --lints block")
        self.assertNotIn("\nfi\n", self.sh[block:call])

    def test_the_help_prints_the_whole_header(self):
        header = self.sh.split("set -uo pipefail", 1)[0].count("\n")
        self.assertIn(f"sed -n '2,{header}p'", self.sh, "--help cuts the header off")


class Selection(unittest.TestCase):
    def test_the_production_targets_are_the_lib_and_the_bins(self):
        self.assertEqual(lt.production_selection({"lib", "bin", "test"}), ["--lib", "--bins"])
        self.assertEqual(lt.production_selection({"bin"}), ["--bins"])
        self.assertEqual(lt.production_selection({"rlib"}), ["--lib"])
        self.assertEqual(lt.production_selection({"test"}), [])

    def test_a_package_cargo_metadata_does_not_know_is_an_error_not_an_empty_selection(self):
        w = Wiring("test_a_cargo_that_fails_is_a_failed_run_never_a_clean_one")
        w.setUp()
        try:
            w.cargo([], [])
            lt._KINDS.clear()
            # the fake cargo's metadata answers only for azlin-proto: asking for azlin-token must not read "no targets"
            c = next(c for c in lt.CRATES if c.name == "azlin-token")
            with self.assertRaises(lt.Broken):
                lt.sweep(c, 1, lt.azul_dir(None))
        finally:
            lt._KINDS.clear()
            w.restore()
            w.tmp.cleanup()

    def test_the_crate_table_names_each_crate_once_in_a_workspace_of_its_own(self):
        self.assertEqual(len(set(lt.CRATE_NAMES)), len(lt.CRATES))
        # X-DELTA-STRUCT4-9: the six azul crates have no baseline rows and wait for their sweep: not in the table the run walks
        self.assertEqual({c.repo for c in lt.CRATES}, {"iso"})
        self.assertEqual({c.repo for c in lt.AZUL_CRATES_PENDING}, {"azul"})
        self.assertEqual(len(lt.AZUL_CRATES_PENDING), 6)
        self.assertEqual(len({c.name for c in lt.CRATES + lt.AZUL_CRATES_PENDING}), len(lt.CRATES) + len(lt.AZUL_CRATES_PENDING))
        for c in lt.CRATES + lt.AZUL_CRATES_PENDING:
            self.assertTrue(c.path.startswith(("crates/",) if c.repo == "iso" else ("libs/", "apps/")), c)

    def test_the_committed_baseline_names_only_crates_the_run_walks(self):
        # X-DELTA-STRUCT4-9: a row of a crate outside CRATES (an azul crate before its sweep) would be a number nobody compares
        rows = lt.parse_baseline(lt.BASELINE.read_text(encoding="utf-8")) if lt.BASELINE.exists() else {}
        self.assertEqual({c for (c, _) in rows} - set(lt.CRATE_NAMES), set(), "a row of a crate the run does not walk")


if __name__ == "__main__":
    unittest.main()
