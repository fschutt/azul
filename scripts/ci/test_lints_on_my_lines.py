#!/usr/bin/env python3
"""Tests of scripts/ci/lints_on_my_lines.py (standard library only): python3 -I scripts/ci/test_lints_on_my_lines.py"""
import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lints_on_my_lines as lint  # noqa: E402

DIFF = """diff --git a/layout/src/a.rs b/layout/src/a.rs
index 111..222 100644
--- a/layout/src/a.rs
+++ b/layout/src/a.rs
@@ -10,0 +11,2 @@ fn old() {
+let x = 1;
+let y = 2;
@@ -30 +32 @@ fn other() {
-let z = 3;
+let z = 4;
diff --git a/layout/src/b.rs b/layout/src/b.rs
new file mode 100644
--- /dev/null
+++ b/layout/src/b.rs
@@ -0,0 +1,3 @@
+one
+two
+three
diff --git a/layout/src/gone.rs b/layout/src/gone.rs
deleted file mode 100644
--- a/layout/src/gone.rs
+++ /dev/null
@@ -1,2 +0,0 @@
-a
-b
"""

SHORT = """layout/src/a.rs:11:5: warning: this could be a `const fn`
layout/src/a.rs:12:1: warning: item in documentation is missing backticks
layout/src/a.rs:20:9: warning: not on an added line
layout/src/a.rs:32:5: error: a changed line
layout/src/b.rs:2:1: warning: in a new file
layout/src/c.rs:1:1: warning: a file the change did not touch
warning: `azul-layout` (lib) generated 5 warnings
"""


class AddedLines(unittest.TestCase):
    def test_a_hunk_adds_the_lines_it_names_and_a_one_line_hunk_has_no_count(self):
        added = lint.added_lines(DIFF)
        self.assertEqual(added["layout/src/a.rs"], {11, 12, 32})
        self.assertEqual(added["layout/src/b.rs"], {1, 2, 3})

    def test_a_deleted_file_adds_nothing_and_is_not_a_key(self):
        self.assertNotIn("layout/src/gone.rs", lint.added_lines(DIFF))
        self.assertNotIn("/dev/null", lint.added_lines(DIFF))


class Findings(unittest.TestCase):
    def test_the_short_format_is_read_and_the_summary_lines_are_not_findings(self):
        found = lint.findings(SHORT)
        self.assertEqual(len(found), 6)
        self.assertEqual(found[0], ("layout/src/a.rs", 11, "warning", "this could be a `const fn`"))
        self.assertEqual(found[3][2], "error")

    def test_a_lint_name_in_brackets_after_the_level_is_accepted(self):
        found = lint.findings("core/src/x.rs:3:7: warning[clippy::doc_markdown]: missing backticks")
        self.assertEqual(found, [("core/src/x.rs", 3, "warning", "missing backticks")])


class OnAddedLines(unittest.TestCase):
    def test_only_a_finding_on_an_added_line_of_a_touched_file_is_mine(self):
        mine = lint.on_added_lines(lint.added_lines(DIFF), lint.findings(SHORT))
        self.assertEqual([(p, n) for p, n, _, _ in mine], [("layout/src/a.rs", 11), ("layout/src/a.rs", 12), ("layout/src/a.rs", 32), ("layout/src/b.rs", 2)])

    def test_nothing_added_means_nothing_is_mine(self):
        self.assertEqual(lint.on_added_lines(lint.added_lines(""), lint.findings(SHORT)), [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
