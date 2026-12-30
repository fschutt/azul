#!/usr/bin/env python3
"""The tests of `scripts/ci/outcome_gate.py --since`: which commits our own CI judges. What each rule finds is in CASES of the gate itself."""

import pathlib
import subprocess
import sys
import tempfile
import unittest

GATE = pathlib.Path(__file__).resolve().parent / "ci" / "outcome_gate.py"
GOOD = "set -e\nmake it\n"
BAD = "set -e\nmake it || true\n"


class Since(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)
        self.home = pathlib.Path(self.folder.name)
        self.repo = self.home / "repo"
        self.note = self.repo / "target" / "green-at.txt"
        self.git(self.home, "init", "-q", "-b", "master", str(self.repo))
        self.first = self.commit("first.sh", GOOD)

    def git(self, where, *words):
        return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@localhost", "-c", "commit.gpgsign=false", *words], cwd=where, check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, name, text):
        (self.repo / name).write_text(text)
        self.git(self.repo, "add", name)
        self.git(self.repo, "commit", "-q", "-m", name)
        return self.git(self.repo, "rev-parse", "HEAD")

    def gate(self, where=None):
        where = where or self.repo
        ran = subprocess.run([sys.executable, str(GATE), "--since", "target/green-at.txt"], cwd=where, capture_output=True, text=True)
        return ran.returncode, ran.stdout + ran.stderr

    def test_the_first_time_only_the_last_commit_is_judged(self):
        self.commit("old.sh", BAD)
        head = self.commit("new.sh", GOOD)
        code, said = self.gate()
        self.assertEqual(code, 0, said)
        self.assertIn("only the last commit is judged", said)
        self.assertEqual(self.note.read_text().strip(), head)

    def test_the_first_time_on_a_branch_every_commit_of_it_is_judged(self):
        self.git(self.repo, "update-ref", "refs/remotes/origin/master", self.first)
        self.commit("old.sh", BAD)
        self.commit("new.sh", GOOD)
        code, said = self.gate()
        self.assertEqual(code, 1, said)
        self.assertIn("old.sh:2: or-true", said)
        self.assertFalse(self.note.exists())

    def test_the_first_time_on_master_only_the_last_commit_is_judged(self):
        self.commit("old.sh", BAD)
        self.git(self.repo, "update-ref", "refs/remotes/origin/master", self.commit("new.sh", GOOD))
        self.assertEqual(self.gate()[0], 0)

    def test_a_red_place_stays_red_until_it_is_fixed(self):
        self.commit("a.sh", GOOD)
        self.assertEqual(self.gate()[0], 0)
        green = self.note.read_text()
        self.commit("b.sh", BAD)
        self.assertEqual(self.gate()[0], 1)
        self.commit("c.sh", GOOD)
        code, said = self.gate()
        self.assertEqual(code, 1, said)
        self.assertIn("b.sh:2: or-true", said)
        self.assertEqual(self.note.read_text(), green)
        fixed = self.commit("b.sh", GOOD)
        self.assertEqual(self.gate()[0], 0)
        self.assertEqual(self.note.read_text().strip(), fixed)

    def test_a_checkout_without_the_older_commits_fetches_the_one_it_needs(self):
        self.commit("a.sh", GOOD)
        self.commit("b.sh", BAD)
        self.commit("c.sh", GOOD)
        self.git(self.repo, "config", "uploadpack.allowAnySHA1InWant", "true")
        small = self.home / "small"
        self.git(self.home, "clone", "-q", "--depth=1", self.repo.as_uri(), str(small))
        (small / "target").mkdir()
        (small / "target" / "green-at.txt").write_text(self.first + "\n")
        code, said = self.gate(small)
        self.assertEqual(code, 1, said)
        self.assertIn("b.sh:2: or-true", said)

    def test_a_note_that_names_no_commit_is_not_green(self):
        self.commit("a.sh", GOOD)
        self.note.parent.mkdir()
        for text in ("", "master\n"):
            self.note.write_text(text)
            code, said = self.gate()
            self.assertEqual(code, 3, said)
            self.assertEqual(self.note.read_text(), text)

    def test_a_commit_that_nobody_has_is_not_green(self):
        self.commit("a.sh", GOOD)
        self.note.parent.mkdir()
        self.note.write_text("1" * 40 + "\n")
        self.assertEqual(self.gate()[0], 3)


if __name__ == "__main__":
    unittest.main()
