#!/usr/bin/env python3
"""Tests of scripts/ci/e2e_shard_gate.py: a slice that is missing, repeated, red or short turns the gate red."""
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent / "ci"))
import e2e_shard_gate as gate  # noqa: E402


def line(k, n, total, ran, passed=None, failed=0, xfailed=0, xpassed=0, skipped=0, pending=0):
    passed = ran - failed - xfailed - xpassed - skipped - pending if passed is None else passed
    return (f"shard={k}/{n} total={total} ran={ran} passed={passed} failed={failed} xfailed={xfailed} "
            f"xpassed={xpassed} skipped={skipped} pending={pending}\n")


class Gate(unittest.TestCase):
    def run_gate(self, files, n, expected):
        with tempfile.TemporaryDirectory() as tmp:
            for name, text in files.items():
                (Path(tmp) / name).write_text(text, encoding="utf-8")
            return gate.check(Path(tmp), n, expected)

    def whole(self, n=3, total=10):
        sizes = [len(range(k, total, n)) for k in range(n)]
        return {f"shard-{k + 1}.txt": line(k + 1, n, total, sizes[k], xfailed=1 if k == 0 else 0) for k in range(n)}

    def test_the_whole_suite_is_green(self):
        findings, tally = self.run_gate(self.whole(), 3, 10)
        self.assertEqual(findings, [])
        self.assertEqual((tally["ran"], tally["xfailed"], tally["passed"]), (10, 1, 9))

    def test_a_slice_that_never_ran_is_red(self):
        files = self.whole()
        del files["shard-2.txt"]
        findings, _ = self.run_gate(files, 3, 10)
        self.assertTrue(any("slice 2/3 left no summary" in f for f in findings))
        self.assertTrue(any("accounted" in f for f in findings))

    def test_slices_that_do_not_add_up_to_the_suite_are_red(self):
        files = self.whole()
        files["shard-3.txt"] = line(3, 3, 10, 2)
        findings, _ = self.run_gate(files, 3, 10)
        self.assertTrue(any("expected 10 scenario(s); accounted 9" in f for f in findings))

    def test_a_failed_or_unexpectedly_passed_scenario_is_red(self):
        files = self.whole()
        files["shard-1.txt"] = line(1, 3, 10, 4, failed=1)
        findings, _ = self.run_gate(files, 3, 10)
        self.assertTrue(any("slice 1/3 is red" in f for f in findings))
        files["shard-1.txt"] = line(1, 3, 10, 4, xpassed=1)
        findings, _ = self.run_gate(files, 3, 10)
        self.assertTrue(any("slice 1/3 is red" in f for f in findings))

    def test_a_slice_of_another_suite_or_another_n_is_red(self):
        files = self.whole()
        files["shard-2.txt"] = line(2, 4, 10, 3)
        findings, _ = self.run_gate(files, 3, 10)
        self.assertTrue(any("says slice 2/4, expected 2/3" in f for f in findings))
        files = self.whole()
        files["shard-2.txt"] = line(2, 3, 12, 3)
        findings, _ = self.run_gate(files, 3, 10)
        self.assertTrue(any("saw 12 scenarios, the checkout holds 10" in f for f in findings))

    def test_a_tally_that_does_not_add_up_and_a_stray_file_are_red(self):
        files = self.whole()
        files["shard-1.txt"] = "shard=1/3 total=10 ran=4 passed=1 failed=0 xfailed=0 xpassed=0 skipped=0 pending=0\n"
        files["shard-4.txt"] = line(4, 4, 10, 1)
        findings, _ = self.run_gate(files, 3, 10)
        self.assertTrue(any("adds up to 1" in f for f in findings))
        self.assertTrue(any("unexpected summary files: shard-4.txt" in f for f in findings))

    def test_garbage_is_red_not_a_crash(self):
        files = self.whole()
        files["shard-1.txt"] = "not a summary\n"
        findings, _ = self.run_gate(files, 3, 10)
        self.assertTrue(any("cannot read the summary line" in f for f in findings))

    def test_the_checkout_count_reads_arrays_and_subfolders(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "e2e" / "sub").mkdir(parents=True)
            (root / "layout" / "tests" / "e2e_fixtures").mkdir(parents=True)
            (root / "e2e" / "a.json").write_text("{}")
            (root / "e2e" / "sub" / "b.json").write_text("[{}, {}, {}]")
            (root / "layout" / "tests" / "e2e_fixtures" / "c.json").write_text("{}")
            self.assertEqual(gate.count_scenarios(root), 5)


if __name__ == "__main__":
    unittest.main()
