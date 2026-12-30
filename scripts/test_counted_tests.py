#!/usr/bin/env python3
"""Tests of scripts/ci/counted_tests.py with a stand-in for cargo. Standard library only."""

import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts/ci/counted_tests.py"
OK = "     Running unittests src/lib.rs (target/debug/deps/x-1)\n\nrunning {n} tests\ntest result: {word}. {passed} passed; {failed} failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s\n"


class CountedTests(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.dir = pathlib.Path(self.folder.name)
        (self.dir / "bin").mkdir()
        cargo = self.dir / "bin/cargo"
        # says what the file says that is named after the package, and ends with its first line
        cargo.write_text(f"#!{sys.executable}\nimport sys, pathlib\nname = sys.argv[sys.argv.index('-p') + 1]\npathlib.Path({str(self.dir)!r}, 'args').open('a').write(' '.join(sys.argv[1:]) + '\\n')\n"
                         f"code, text = pathlib.Path({str(self.dir)!r}, name).read_text().split('\\n', 1)\nprint(text)\nsys.exit(int(code))\n")
        cargo.chmod(0o755)

    def tearDown(self):
        self.folder.cleanup()

    def says(self, package, passed, failed=0, code=0, text=None):
        text = OK.format(n=passed + failed, word="FAILED" if failed else "ok", passed=passed, failed=failed) if text is None else text
        (self.dir / package).write_text(f"{code}\n{text}")

    def run_it(self, rows, *args, link=None):
        (self.dir / "list").write_text("# a comment\n" + rows)
        env = {**os.environ, "PATH": f"{self.dir / 'bin'}{os.pathsep}{os.environ['PATH']}", "AZ_LINK_PATH": str(link or "")}
        done = subprocess.run([sys.executable, str(SCRIPT), "--list", str(self.dir / "list"), "--out", str(self.dir / "out"), *args], env=env, capture_output=True, text=True)
        return done.returncode, done.stdout + done.stderr

    def test_the_noted_number_and_more_are_green_and_one_fewer_is_red(self):
        self.says("a", 10)
        self.assertEqual(self.run_it("a | 10 | - | -p a\n")[0], 0)
        code, text = self.run_it("a | 7 | - | -p a --features x\n")
        self.assertEqual(code, 0, text)
        self.assertIn("3 more than noted", text)
        code, text = self.run_it("a | 11 | - | -p a\n")
        self.assertEqual(code, 1, text)
        self.assertIn("1 fewer than the 11", text)
        self.assertIn("test --locked -p a --features x --no-fail-fast", (self.dir / "args").read_text())

    def test_the_binaries_of_a_crate_are_added_and_ignored_tests_do_not_count(self):
        self.says("a", 0, text=OK.format(n=4, word="ok", passed=4, failed=0) + OK.format(n=3, word="ok", passed=3, failed=0))
        self.assertEqual(self.run_it("a | 7 | - | -p a\n")[0], 0)
        self.assertEqual(self.run_it("a | 8 | - | -p a\n")[0], 1)

    def test_a_failure_a_run_without_tests_and_an_empty_binary_are_red(self):
        self.says("a", 9, failed=1, code=101)
        self.says("b", 0, text="error: could not compile", code=101)
        self.says("c", 0, text="nothing ran")
        self.says("d", 0, text=OK.format(n=0, word="ok", passed=0, failed=0) + OK.format(n=5, word="ok", passed=5, failed=0))
        for name in "abcd":
            code, text = self.run_it(f"{name} | 1 | - | -p {name}\n")
            self.assertEqual(code, 1, text)

    def test_a_program_that_crashed_beside_enough_passed_tests_is_red_and_what_failed_is_said(self):
        good = OK.format(n=9, word="ok", passed=9, failed=0)
        self.says("a", 0, text=good + "error: test failed, to rerun pass `--test x`\n", code=101)
        code, text = self.run_it("a | 9 | - | -p a\n")
        self.assertEqual(code, 1, text)
        self.assertIn("    error: test failed, to rerun pass", text)
        # and a failed test is red whatever cargo ended with
        self.says("a", 0, text="test m::t ... FAILED\n" + OK.format(n=10, word="FAILED", passed=9, failed=1), code=0)
        code, text = self.run_it("a | 9 | - | -p a\n")
        self.assertEqual(code, 1, text)
        self.assertIn("    test m::t ... FAILED", text)

    def test_a_row_without_a_number_or_without_its_library_is_red_and_never_left_out(self):
        self.says("a", 5)
        code, text = self.run_it("a | 0 | - | -p a\n")
        self.assertEqual(code, 1)
        self.assertIn("no number is noted", text)
        code, text = self.run_it("a | 5 | libazul | -p a\n")
        self.assertEqual(code, 1)
        self.assertIn("AZ_LINK_PATH", text)
        (self.dir / "libazul.so").write_text("x")
        self.assertEqual(self.run_it("a | 5 | libazul | -p a\n", link=self.dir)[0], 0)

    def test_a_note_raises_numbers_and_never_lowers_one(self):
        self.says("a", 12)
        self.says("b", 3)
        self.assertEqual(self.run_it("a | 0 | - | -p a\nb | 2 | - | -p b\n", "--note")[0], 0)
        self.assertEqual((self.dir / "list").read_text(), "# a comment\na | 12 | - | -p a\nb | 3 | - | -p b\n")
        code, _ = self.run_it("a | 12 | - | -p a\nb | 4 | - | -p b\n", "--note")
        self.assertEqual(code, 1)
        self.assertIn("b | 4 |", (self.dir / "list").read_text())
        # beside a red row nothing is noted, also not the row that could be raised
        self.assertEqual(self.run_it("a | 5 | - | -p a\nb | 4 | - | -p b\n", "--note")[0], 1)
        self.assertIn("a | 5 |", (self.dir / "list").read_text())

    def test_a_list_or_a_name_that_does_not_fit_stops_the_run(self):
        self.says("a", 1)
        for rows in ["", "a | x | - | -p a\n", "a | 1 | -p a\n", "a | 1 | - | -p a\na | 1 | - | -p a\n"]:
            self.assertNotEqual(self.run_it(rows)[0], 0, rows)
        self.assertNotEqual(self.run_it("a | 1 | - | -p a\n", "b")[0], 0)

    def test_the_list_of_the_repository_has_the_crates_of_storage_and_sync_with_their_features(self):
        text = (ROOT / "scripts/ci/counted_tests.txt").read_text()
        rows = {parts[0].strip(): [part.strip() for part in parts[1:]] for parts in (line.split("|") for line in text.splitlines() if line.strip() and not line.startswith("#"))}
        self.assertEqual(sorted(rows), ["app-identity", "beneath", "bridge", "bridge-keys", "cloud-kit", "cloud-kit-bare", "cluster-map", "content", "dav-core", "dav-ui", "drive", "drive-cli", "fn", "linkkit", "linkpass", "mesh", "metrics", "secrets", "sim", "space-kit", "space-log", "space-log-doc", "space-log-lib", "storage", "storage-azul", "storage-client", "storage-drives", "storage-sdk", "tasks-core", "together", "together-ui", "wire"])
        self.assertIn("--features encryption,sealed-stream,index-cache", rows["storage"][2])
        self.assertIn("--features encryption,state-db", rows["cloud-kit"][2])


if __name__ == "__main__":
    unittest.main()
