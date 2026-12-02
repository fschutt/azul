#!/usr/bin/env python3
"""Tests of clippy_filtered.py: the sorting of findings and the reading of a diff. No cargo.

    python3 scripts/ci/test_clippy_filtered.py
"""
import json
import os
import subprocess
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import clippy_filtered as cf  # noqa: E402


def diagnostic(code, path, first, last=None, text="a finding", level="warning"):
    """One line of cargo's JSON stream: a compiler message with a primary span."""
    return json.dumps(
        {
            "reason": "compiler-message",
            "message": {
                "level": level,
                "message": text,
                "code": {"code": code} if code else None,
                "spans": [
                    {"is_primary": True, "file_name": path, "line_start": first, "line_end": last or first, "column_start": 1}
                ],
                "rendered": f"{level}: {text}\n --> {path}:{first}\n",
            },
        }
    )


class Sorting(unittest.TestCase):
    def test_a_lint_that_is_not_allowed_fails_wherever_it_fires(self):
        items = list(cf.findings([diagnostic("clippy::needless_return", "a.rs", 3)]))
        failures, ignored = cf.sort_findings(items, {"doc_markdown"}, {"a.rs": set()})
        self.assertEqual(len(failures), 1)
        self.assertEqual(ignored, {})

    def test_an_allowed_lint_is_ignored_off_the_changed_lines_and_fails_on_them(self):
        items = list(
            cf.findings(
                [
                    diagnostic("clippy::doc_markdown", "a.rs", 10),
                    diagnostic("clippy::doc_markdown", "a.rs", 20, text="mine"),
                ]
            )
        )
        failures, ignored = cf.sort_findings(items, {"doc_markdown"}, {"a.rs": {20}})
        self.assertEqual([f[3] for f in failures], ["mine"])
        self.assertEqual(ignored, {"doc_markdown": 1})

    def test_a_multi_line_finding_that_touches_a_changed_line_counts(self):
        items = list(cf.findings([diagnostic("clippy::too_long_first_doc_paragraph", "a.rs", 5, 9)]))
        failures, _ = cf.sort_findings(items, {"too_long_first_doc_paragraph"}, {"a.rs": {7}})
        self.assertEqual(len(failures), 1)

    def test_without_a_base_an_allowed_lint_is_never_a_failure(self):
        items = list(cf.findings([diagnostic("clippy::doc_markdown", "a.rs", 10)]))
        failures, ignored = cf.sort_findings(items, {"doc_markdown"}, None)
        self.assertEqual(failures, [])
        self.assertEqual(ignored, {"doc_markdown": 1})

    def test_a_rustc_lint_has_no_clippy_prefix_and_fails_unless_allowed(self):
        items = list(cf.findings([diagnostic("unused_imports", "a.rs", 1)]))
        failures, _ = cf.sort_findings(items, set(), None)
        self.assertEqual(len(failures), 1)

    def test_the_summary_lines_of_rustc_and_the_same_finding_twice_are_not_findings(self):
        stream = [
            diagnostic(None, "", 0, text="aborting due to 3 previous errors", level="error"),
            diagnostic(None, "", 0, text="12 warnings emitted"),
            diagnostic("clippy::doc_markdown", "a.rs", 4),
            diagnostic("clippy::doc_markdown", "a.rs", 4),
            "not json at all",
            json.dumps({"reason": "compiler-artifact"}),
        ]
        self.assertEqual(len(list(cf.findings(stream))), 1)


class Diff(unittest.TestCase):
    def test_the_lines_a_branch_added_are_read_from_the_hunks(self):
        with tempfile.TemporaryDirectory() as directory:
            def git(*args):
                subprocess.run(["git", *args], cwd=directory, check=True, capture_output=True)

            git("init", "-q")
            git("config", "user.email", "t@example.com")
            git("config", "user.name", "t")
            path = os.path.join(directory, "a.rs")
            with open(path, "w", encoding="utf-8") as f:
                f.write("one\ntwo\nthree\nfour\nfive\n")
            git("add", "a.rs")
            git("commit", "-q", "-m", "base")
            with open(path, "w", encoding="utf-8") as f:
                f.write("one\nTWO\nthree\nfour\nfive\nsix\nseven\n")
            git("commit", "-q", "-am", "change")
            cwd = os.getcwd()
            try:
                os.chdir(directory)
                lines = cf.changed_lines("HEAD~1")
            finally:
                os.chdir(cwd)
            self.assertEqual(lines, {"a.rs": {2, 6, 7}})


if __name__ == "__main__":
    unittest.main()
