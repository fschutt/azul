#!/usr/bin/env python3
"""The tests of scripts/ci/test_files_gate.py."""

import pathlib
import subprocess
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE / "ci"))
import test_files_gate as gate  # noqa: E402


def wrong(files, gates=(), left=()):
    return gate.judge(files, list(gates), list(left))[1]


class Files(unittest.TestCase):
    def test_a_script_that_no_line_names_is_told(self):
        found = wrong(["scripts/test_page.py", "scripts/test_other.py"], [("page", "python3 -I scripts/test_page.py")])
        self.assertEqual(len(found), 1)
        self.assertIn("scripts/test_other.py", found[0])

    def test_the_names_that_say_test(self):
        yes = ["a/test_x.py", "a/x_test.py", "a/x-test.sh", "test-x.sh", "a/x.test.js", "a/b/x.test.mjs"]
        no = ["a/latest.py", "a/testing.py", "a/x.py", "a/test_x.rs", "a/contest.sh"]
        self.assertEqual([one for one in yes + no if gate.IS_TEST.search(one)], yes)

    def test_a_pattern_a_loop_and_discover_run_what_they_name(self):
        files = ["s/ci/test_a.py", "s/ci/test_b.py", "t/in-go-test.py", "t/in-env-test.py", "t/rows_test.py"]
        gates = [("one", "for t in s/ci/test_*.py; do python3 $t; done"), ("two", 'for t in go env; do python3 -I "t/in-$t-test.py" || exit 1; done'),
                 ("three", "python3 -m unittest discover -s t -p rows_test.py")]
        self.assertEqual(wrong(files, gates), [])

    def test_two_loops_of_one_line_run_the_scripts_of_both(self):
        files = ["a/x-test.py", "a/y-test.py", "b/z-test.py"]
        line = 'for t in x y; do python3 "a/$t-test.py"; done && for t in z; do python3 "b/$t-test.py" "$(mktemp -d)"; done'
        self.assertEqual(wrong(files, [("both", line)]), [])

    def test_a_pattern_does_not_reach_into_the_folders_below(self):
        self.assertEqual(len(wrong(["s/test_a.py", "s/deep/test_b.py"], [("one", "python3 s/test_*.py")])), 1)

    def test_the_same_name_in_another_folder_is_another_script(self):
        self.assertEqual(len(wrong(["a/test_x.py", "b/test_x.py"], [("one", "python3 a/test_x.py")])), 1)

    def test_a_line_of_the_list_holds_while_nobody_runs_the_script(self):
        line = ("a/test_phone.py", "it needs a phone", "lane PHONE, before a release")
        self.assertEqual(wrong(["a/test_phone.py"], [], [line]), [])
        self.assertIn("the line goes", wrong(["a/test_phone.py"], [("one", "python3 a/test_phone.py")], [line])[0])
        self.assertIn("no such test script", wrong(["a/test_other.py"], [("one", "python3 a/test_other.py")], [line])[0])

    def test_a_list_that_does_not_read_is_no_yes(self):
        for text in ("a/test_x.py | no reason", "a/test_x.py |  | nobody"):
            with self.assertRaises(gate.CannotJudge):
                gate.rows(text, 3, "list")
        with self.assertRaises(gate.CannotJudge):
            gate.judge(["README.md"], [], [])

    def test_it_stops_a_new_script_in_this_repository(self):
        """The whole way: a script that stands in no line, in a repository of its own."""
        import shutil
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            top = pathlib.Path(folder)
            (top / "scripts/ci").mkdir(parents=True)
            shutil.copy(HERE / "ci/test_files_gate.py", top / "scripts/ci/test_files_gate.py")
            (top / gate.GATES).write_text("one | python3 scripts/test_one.py\n")
            (top / gate.LEFT).write_text("# nothing\n")
            (top / "scripts/test_one.py").write_text("")

            def run():
                subprocess.run(["git", "-C", folder, "add", "-A"], check=True)
                return subprocess.run([sys.executable, str(top / "scripts/ci/test_files_gate.py")], capture_output=True, text=True)

            subprocess.run(["git", "init", "-q", folder], check=True)
            self.assertEqual(run().returncode, 1, "the gate itself is named like a test and stands in no line")
            (top / gate.LEFT).write_text("scripts/ci/test_files_gate.py | it is the gate | the gates\n")
            self.assertEqual(run().returncode, 0)
            (top / "scripts/test_two.py").write_text("")
            red = run()
            self.assertEqual(red.returncode, 1)
            self.assertIn("scripts/test_two.py", red.stdout)
            (top / gate.LEFT).unlink()
            self.assertEqual(run().returncode, 3, "a list that is gone is no yes")


if __name__ == "__main__":
    unittest.main()
