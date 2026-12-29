#!/usr/bin/env python3
"""Tests of left_branches.py with a small repository and its clone."""
import contextlib
import io
import os
import pathlib
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import left_branches  # noqa: E402

DAY = 86400
NOW = 1_800_000_000


class LeftBranches(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name)
        self.repo = self.root / "repo"
        self.git(self.root, "init", "-q", "-b", "master", "repo")
        self.commit("master", 30, "a.txt", "one\ntwo\nthree\n", "the start")

    def git(self, where, *args, days=0):
        when = f"{NOW - days * DAY} +0000"
        env = {"PATH": os.environ["PATH"], "HOME": str(self.root), "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "Ada", "GIT_AUTHOR_EMAIL": "ada@example.org",
               "GIT_COMMITTER_NAME": "Ada", "GIT_COMMITTER_EMAIL": "ada@example.org", "GIT_AUTHOR_DATE": when, "GIT_COMMITTER_DATE": when}
        subprocess.run(["git", "-C", str(where), *args], env=env, check=True, capture_output=True, timeout=60)

    def commit(self, branch, days, name, text, subject):
        """A commit on `branch`, which begins at master when it is new."""
        known = subprocess.run(["git", "-C", str(self.repo), "rev-parse", "-q", "--verify", branch], capture_output=True, timeout=60).returncode == 0
        if known or branch != "master":
            self.git(self.repo, "switch", "-q", *([] if known else ["-c"]), branch, *([] if known else ["master"]))
        (self.repo / name).write_text(text)
        self.git(self.repo, "add", name)
        self.git(self.repo, "commit", "-q", "-m", subject, days=days)
        self.git(self.repo, "switch", "-q", "master")

    def listed(self, *args, clone=()):
        self.git(self.root, "clone", "-q", *clone, self.repo.as_uri(), "clone")
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = left_branches.main(["--repo", str(self.root / "clone"), *args], now=NOW)
        return code, out.getvalue().splitlines(), err.getvalue()

    def test_old_work_that_nobody_landed_is_listed_the_oldest_first(self):
        self.commit("ci-wip/old", 5, "b.txt", "b\n" * 7, "seven lines")
        self.commit("ci-wip/older", 9, "c.txt", "c\n", "one line")
        self.commit("ci-wip/young", 2, "d.txt", "d\n", "still in work")
        self.commit("feature/old", 9, "e.txt", "e\n", "not a branch of a lane")
        code, lines, _ = self.listed()
        self.assertEqual(code, 0)
        self.assertEqual([line.split()[:5] for line in lines[:-1]], [["9", "days", "1", "lines", "ci-wip/older"], ["5", "days", "7", "lines", "ci-wip/old"]])
        self.assertIn("Ada, 2027-01-10: seven lines", lines[1])
        self.assertIn("2 branches older than 3 days", lines[-1])

    def test_what_was_landed_is_not_listed(self):
        self.commit("ci-wip/picked", 9, "b.txt", "b\n", "one")
        self.commit("ci-wip/squashed", 9, "c.txt", "c\n", "one")
        self.commit("ci-wip/squashed", 8, "c.txt", "c\nc\n", "two")
        self.commit("ci-wip/merged", 9, "d.txt", "d\n", "one")
        self.git(self.repo, "cherry-pick", "ci-wip/picked", days=7)
        self.git(self.repo, "merge", "-q", "--squash", "ci-wip/squashed")
        self.git(self.repo, "commit", "-q", "-m", "both", days=7)
        self.git(self.repo, "merge", "-q", "--no-ff", "-m", "merge", "ci-wip/merged", days=7)
        # the base goes on with a line of the picked commit
        self.commit("master", 1, "b.txt", "another\n", "later")
        self.assertEqual(self.listed()[1], ["0 branches older than 3 days hold something that origin/master does not have"])

    def test_a_branch_that_no_longer_fits_says_so(self):
        self.commit("ci-wip/late", 9, "a.txt", "one\nmine\nthree\n", "my two")
        self.commit("master", 4, "a.txt", "one\nyours\nthree\n", "your two")
        lines = self.listed()[1]
        self.assertIn("ci-wip/late  conflict  Ada", lines[0])

    def test_a_clone_without_its_history_is_no_answer(self):
        self.commit("ci-wip/old", 5, "b.txt", "b\n", "one")
        code, lines, said = self.listed(clone=("--depth", "1", "--no-single-branch"))
        self.assertEqual((code, lines), (2, []))
        self.assertIn("fetch-depth: 0", said)

    def test_a_folder_without_git_is_no_answer(self):
        out = io.StringIO()
        with contextlib.redirect_stderr(out):
            self.assertEqual(left_branches.main(["--repo", str(self.root)], now=NOW), 2)
        self.assertEqual(len(out.getvalue().splitlines()), 1)


if __name__ == "__main__":
    unittest.main()
