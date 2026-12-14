#!/usr/bin/env python3
"""Tests of scripts/ci/check_job_graph.py, the release gate of .github/workflows/rust.yml.

    python3 scripts/test_check_job_graph.py        (standard library only)
"""
import importlib.util
import json
import pathlib
import subprocess
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "ci" / "check_job_graph.py"
WORKFLOW = HERE.parent / ".github" / "workflows" / "rust.yml"

spec = importlib.util.spec_from_file_location("check_job_graph", SCRIPT)
cjg = importlib.util.module_from_spec(spec)
sys.modules["check_job_graph"] = cjg
spec.loader.exec_module(cjg)

REAL = WORKFLOW.read_text(encoding="utf-8")

# A workflow of five jobs: a check, a build, the gate, a publisher behind it, and an experimental job.
SMALL = """name: small
on: workflow_dispatch
jobs:
  lint:
    runs-on: ubuntu-22.04
    if: github.event_name != 'workflow_dispatch' || github.event.inputs.run_mode == 'ci' || github.event.inputs.run_mode == 'website' || github.event.inputs.run_mode == 'deploy'
    steps:
      - run: echo lint
  build:
    needs: [lint]
    runs-on: ubuntu-22.04
    if: github.event_name != 'workflow_dispatch' || github.event.inputs.run_mode == 'ci' || github.event.inputs.run_mode == 'website' || github.event.inputs.run_mode == 'deploy'
    steps:
      - run: echo build
  release_gate:
    if: ${{ !cancelled() && (github.event.inputs.run_mode == 'deploy' || github.event.inputs.run_mode == 'website') }}
    needs:
      # a comment inside the list
      - lint
      - build
    runs-on: ubuntu-22.04
    steps:
      - run: echo gate
  deploy_pages:
    needs: [release_gate, build]
    if: github.event.inputs.run_mode == 'deploy' || github.event.inputs.run_mode == 'website'
    runs-on: ubuntu-22.04
    steps:
      - uses: actions/deploy-pages@abc # v1
  experimental:
    runs-on: ubuntu-22.04
    continue-on-error: true
    steps:
      - run: echo experimental
"""


def in_gate(text, old, new):
    """Replace the first `old` after the header of release_gate (the needs list of the gate, not another job's)."""
    at = text.index("\n  release_gate:\n")
    i = text.index(old, at)
    return text[:i] + new + text[i + len(old):]


def with_allow(names, fn):
    """Run fn with ALLOW and MUST_GATE replaced for the small workflow."""
    old_allow, old_must = dict(cjg.ALLOW), cjg.MUST_GATE
    cjg.ALLOW.clear()
    cjg.ALLOW.update({n: "test" for n in names})
    cjg.MUST_GATE = ("lint",)
    try:
        return fn()
    finally:
        cjg.ALLOW.clear()
        cjg.ALLOW.update(old_allow)
        cjg.MUST_GATE = old_must


class Parser(unittest.TestCase):
    def test_needs_in_the_three_shapes_and_a_folded_if(self):
        text = """jobs:
  a:
    needs: b
    steps: []
  b:
    needs: [a, c]
    if: >-
      github.event_name == 'push'
      && github.ref == 'refs/heads/master'
    steps: []
  c:
    needs:
      - a   # a comment
      # between
      - b
    continue-on-error: true
    steps: []
"""
        jobs = cjg.parse_jobs(text)
        self.assertEqual(jobs["a"].needs, ["b"])
        self.assertEqual(jobs["b"].needs, ["a", "c"])
        self.assertEqual(jobs["b"].cond, "github.event_name == 'push' && github.ref == 'refs/heads/master'")
        self.assertEqual(jobs["c"].needs, ["a", "b"])
        self.assertEqual(jobs["c"].coe, "true")

    def test_the_real_workflow_has_its_jobs(self):
        jobs = cjg.parse_jobs(REAL)
        for name in ("release_gate", "deploy_pages", "publish_safety", "feature_matrix_check", "pypi", "pypi_wheels", "crates-io"):
            self.assertIn(name, jobs)


class Expressions(unittest.TestCase):
    STANDARD = (
        "github.event_name != 'workflow_dispatch' || github.event.inputs.run_mode == 'ci' || "
        "github.event.inputs.run_mode == 'deploy' || github.event.inputs.run_mode == 'website'"
    )

    def test_the_standard_condition_runs_in_ci_website_and_deploy_but_not_in_demos(self):
        for mode, want in (("ci", True), ("website", True), ("deploy", True), ("demos", False)):
            self.assertEqual(cjg.evaluate(self.STANDARD, mode)[0], want, mode)

    def test_a_mode_only_condition(self):
        cond = "github.event.inputs.run_mode == 'deploy'"
        self.assertEqual([m for m in ("ci", "website", "deploy") if cjg.evaluate(cond, m)[0]], ["deploy"])

    def test_the_branch_clause_is_true_for_a_manual_run(self):
        cond = f"({self.STANDARD}) && (github.ref == 'refs/heads/master' || startsWith(github.ref, 'refs/tags/') || github.event_name == 'workflow_dispatch')"
        self.assertTrue(cjg.evaluate(cond, "website")[0])

    def test_a_status_function_is_noticed(self):
        self.assertEqual(cjg.evaluate("${{ !cancelled() && github.event.inputs.run_mode == 'deploy' }}", "deploy"), (True, True))
        self.assertEqual(cjg.evaluate("${{ !cancelled() && github.event.inputs.run_mode == 'deploy' }}", "ci"), (False, True))

    def test_what_it_does_not_know_is_an_error_and_not_a_guess(self):
        with self.assertRaises(cjg.UnknownExpression):
            cjg.evaluate("needs.build.outputs.ready == 'true'", "deploy")
        with self.assertRaises(cjg.UnknownExpression):
            cjg.evaluate("hashFiles('x') != ''", "deploy")


class Structure(unittest.TestCase):
    def test_the_real_workflow_is_right(self):
        self.assertEqual(cjg.check(cjg.parse_jobs(REAL)), [])

    def test_the_small_workflow_is_right_with_its_allow_list(self):
        problems = with_allow(["experimental"], lambda: cjg.check(cjg.parse_jobs(SMALL)))
        self.assertEqual(problems, [])

    def test_a_job_that_nobody_gated_is_found(self):
        problems = with_allow([], lambda: cjg.check(cjg.parse_jobs(SMALL)))
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("experimental", problems[0])
        self.assertIn("not in the needs", problems[0])

    def test_a_new_job_of_the_real_workflow_is_found(self):
        text = REAL.rstrip("\n") + "\n\n  brand_new_job:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo new\n"
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("brand_new_job", problems[0])

    def test_a_new_job_in_the_needs_of_the_gate_is_fine(self):
        text = REAL.rstrip("\n") + "\n\n  brand_new_job:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: echo new\n"
        text = in_gate(text, "      - supply_chain_preflight\n", "      - brand_new_job\n      - supply_chain_preflight\n")
        self.assertEqual(cjg.check(cjg.parse_jobs(text)), [])

    def test_a_publisher_that_does_not_need_the_gate_is_found(self):
        text = REAL.replace("needs: [release_gate, publish_safety, layout_feature_check]", "needs: [publish_safety, layout_feature_check]")
        self.assertNotEqual(text, REAL)
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertTrue(any("crates-io" in p and "publishes" in p for p in problems), problems)

    def test_a_new_publisher_in_the_needs_of_the_gate_is_found(self):
        text = REAL.rstrip("\n") + "\n\n  brand_new_push:\n    runs-on: ubuntu-22.04\n    steps:\n      - run: npm publish\n"
        text = in_gate(text, "      - supply_chain_preflight\n", "      - brand_new_push\n      - supply_chain_preflight\n")
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertTrue(any("brand_new_push" in p and "publishes" in p for p in problems), problems)

    def test_a_dry_run_and_a_message_do_not_make_a_publisher(self):
        job = cjg.Job("x", 1, body=["      - run: cargo publish --dry-run -p azul-css", '          print(f"::error::cargo publish strips the patch")', "          echo git push"])
        self.assertEqual(job.publishes(), [])

    def test_deploy_pages_without_the_gate_is_found(self):
        text = REAL.replace("needs: [release_gate, test_lib,", "needs: [test_lib,")
        self.assertNotEqual(text, REAL)
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertTrue(any("deploy_pages" in p for p in problems), problems)

    def test_a_named_gate_job_cannot_leave_the_gate(self):
        text = in_gate(REAL, "      - publish_safety\n", "")
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertTrue(any("`publish_safety` has to be in the needs" in p for p in problems), problems)

    def test_a_gate_that_skips_when_a_job_fails_is_found(self):
        text = REAL.replace("if: ${{ !cancelled() && (github.event.inputs.run_mode == 'deploy'", "if: ${{ (github.event.inputs.run_mode == 'deploy'")
        self.assertNotEqual(text, REAL)
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertTrue(any("status function" in p for p in problems), problems)

    def test_a_cycle_is_found(self):
        text = in_gate(REAL, "      - supply_chain_preflight\n", "      - deploy_pages\n      - supply_chain_preflight\n")
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertTrue(any("cycle" in p for p in problems), problems)

    def test_no_gate_at_all_is_found(self):
        text = SMALL.replace("release_gate", "something_else")
        self.assertIn("there is no job `release_gate`", cjg.check(cjg.parse_jobs(text))[0])

    def test_coverage_is_a_report_of_the_mode_ci_and_not_a_gate(self):
        jobs = cjg.parse_jobs(REAL)
        self.assertNotIn("coverage", jobs[cjg.GATE].needs)
        self.assertNotIn("coverage", jobs["deploy_pages"].needs)
        self.assertIn("coverage", cjg.ALLOW)
        for mode, want in (("ci", True), ("website", False), ("deploy", False)):
            self.assertEqual(cjg.will_run(jobs, mode)["coverage"], want, mode)

    def test_the_rust9x_build_runs_in_no_mode(self):
        jobs = cjg.parse_jobs(REAL)
        self.assertIn("build_rust9x", cjg.ALLOW)
        for mode in ("ci", "website", "deploy"):
            self.assertFalse(cjg.will_run(jobs, mode)["build_rust9x"], mode)

    def test_a_deploy_that_waits_for_a_job_that_does_not_run_is_found(self):
        old = "build_website_skeleton, docs_pdf"
        text = REAL.replace(old, "build_website_skeleton, coverage, docs_pdf")
        self.assertNotEqual(text, REAL)
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertTrue(any("`deploy_pages`" in p and "`coverage`" in p and "skipped" in p for p in problems), problems)


class Verdict(unittest.TestCase):
    def needs_of(self, jobs, overrides=None, mode="website"):
        runs = cjg.will_run(jobs, mode)
        out = {j: {"result": "success" if runs[j] else "skipped"} for j in jobs[cjg.GATE].needs}
        out.update({k: {"result": v} for k, v in (overrides or {}).items()})
        return out

    def test_a_run_where_everything_passed_may_publish(self):
        jobs = cjg.parse_jobs(REAL)
        for mode in cjg.GATED_MODES:
            _, bad = cjg.verdict(jobs, mode, self.needs_of(jobs, mode=mode))
            self.assertEqual(bad, [], mode)

    def test_the_failed_publish_safety_stops_the_run(self):
        # the run of 2026-12-05: Publish safety failed, and the Pages deploy went on
        jobs = cjg.parse_jobs(REAL)
        _, bad = cjg.verdict(jobs, "website", self.needs_of(jobs, {"publish_safety": "failure"}))
        self.assertEqual(bad, ["`publish_safety` finished with `failure`"])

    def test_a_cancelled_job_stops_the_run(self):
        jobs = cjg.parse_jobs(REAL)
        _, bad = cjg.verdict(jobs, "deploy", self.needs_of(jobs, {"feature_matrix_check": "cancelled"}, mode="deploy"))
        self.assertEqual(len(bad), 1)

    def test_a_job_that_was_skipped_without_cause_stops_the_run(self):
        jobs = cjg.parse_jobs(REAL)
        _, bad = cjg.verdict(jobs, "website", self.needs_of(jobs, {"supply_chain_preflight": "skipped"}))
        self.assertEqual(len(bad), 1)
        self.assertIn("supply_chain_preflight", bad[0])

    def test_a_job_that_is_skipped_for_the_mode_passes(self):
        jobs = cjg.parse_jobs(REAL)
        # demos never runs in a website run; build_dll_linux does not run in a ci run, but does in a website run
        needs = self.needs_of(jobs)
        self.assertEqual(needs["demos"]["result"], "skipped")
        self.assertEqual(cjg.verdict(jobs, "website", needs)[1], [])
        needs["build_dll_linux"] = {"result": "skipped"}
        self.assertEqual(len(cjg.verdict(jobs, "website", needs)[1]), 1)

    def test_a_failing_docs_lock_blocks_the_gate(self):
        # the owner's wording is locked; the job docs_lock compares the hash with the secret, and release_gate needs it
        jobs = cjg.parse_jobs(REAL)
        self.assertIn("docs_lock", jobs[cjg.GATE].needs)
        self.assertIn("docs_lock", cjg.MUST_GATE)
        for mode in cjg.GATED_MODES:
            _, bad = cjg.verdict(jobs, mode, self.needs_of(jobs, {"docs_lock": "failure"}, mode=mode))
            self.assertEqual(bad, ["`docs_lock` finished with `failure`"], mode)

    def test_a_docs_lock_that_did_not_run_blocks_the_gate(self):
        jobs = cjg.parse_jobs(REAL)
        _, bad = cjg.verdict(jobs, "website", self.needs_of(jobs, {"docs_lock": "skipped"}))
        self.assertEqual(len(bad), 1)
        self.assertIn("docs_lock", bad[0])

    def test_the_gate_check_is_red_when_docs_lock_leaves_the_gate(self):
        text = in_gate(REAL, "      - docs_lock\n", "")
        problems = cjg.check(cjg.parse_jobs(text))
        self.assertTrue(any("`docs_lock` has to be in the needs" in p for p in problems), problems)

    def test_a_missing_result_stops_the_run(self):
        jobs = cjg.parse_jobs(REAL)
        needs = self.needs_of(jobs)
        del needs["test_lib"]
        self.assertEqual(len(cjg.verdict(jobs, "website", needs)[1]), 1)


class CommandLine(unittest.TestCase):
    def run_script(self, *args, env=None):
        import os

        full = dict(os.environ)
        full.update(env or {})
        return subprocess.run([sys.executable, str(SCRIPT), *args], capture_output=True, text=True, env=full)

    def test_check_is_green_on_the_real_workflow(self):
        result = self.run_script("check")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("job graph ok", result.stdout)

    def test_verdict_fails_for_a_failed_job_and_passes_for_a_green_run(self):
        jobs = cjg.parse_jobs(REAL)
        runs = cjg.will_run(jobs, "website")
        green = {j: {"result": "success" if runs[j] else "skipped"} for j in jobs[cjg.GATE].needs}
        ok = self.run_script("verdict", env={"RUN_MODE": "website", "NEEDS": json.dumps(green)})
        self.assertEqual(ok.returncode, 0, ok.stdout + ok.stderr)
        red = dict(green, publish_safety={"result": "failure"})
        bad = self.run_script("verdict", env={"RUN_MODE": "website", "NEEDS": json.dumps(red)})
        self.assertEqual(bad.returncode, 1, bad.stdout)
        self.assertIn("publish_safety", bad.stdout)
        self.assertIn("Nothing is deployed or published", bad.stdout)

    def test_verdict_refuses_a_ci_run(self):
        result = self.run_script("verdict", env={"RUN_MODE": "ci", "NEEDS": "{}"})
        self.assertEqual(result.returncode, 1)


if __name__ == "__main__":
    unittest.main(verbosity=2)
