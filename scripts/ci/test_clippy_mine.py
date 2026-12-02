#!/usr/bin/env python3
"""Tests of scripts/ci/clippy_mine.py, the classifier of the clippy gate (python3 -I scripts/ci/test_clippy_mine.py)."""
import json
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import clippy_mine as cm  # noqa: E402

DIFF = """diff --git a/layout/src/a.rs b/layout/src/a.rs
--- a/layout/src/a.rs
+++ b/layout/src/a.rs
@@ -10,0 +11,3 @@ fn x() {
+one
+two
+three
@@ -40,2 +43 @@ fn y() {
-gone
-gone
+kept
diff --git a/layout/src/new.rs b/layout/src/new.rs
new file mode 100644
--- /dev/null
+++ b/layout/src/new.rs
@@ -0,0 +1,5 @@
+a
diff --git a/layout/src/removed.rs b/layout/src/removed.rs
deleted file mode 100644
--- a/layout/src/removed.rs
+++ /dev/null
@@ -1,4 +0,0 @@
-a
"""


def message(lint, path, line, level="warning"):
    return json.dumps(
        {
            "reason": "compiler-message",
            "message": {
                "level": level,
                "code": {"code": lint} if lint else None,
                "message": f"{lint} here",
                "rendered": f"{level}: {lint} at {path}:{line}\n",
                "spans": [{"is_primary": True, "file_name": path, "line_start": line}],
            },
        }
    )


class AddedLines(unittest.TestCase):
    def test_the_lines_a_diff_adds(self):
        added = cm.added_lines(DIFF)
        self.assertEqual(added["layout/src/a.rs"], [(11, 13), (43, 43)])
        self.assertEqual(added["layout/src/new.rs"], [(1, 5)])
        self.assertEqual(added.get("layout/src/removed.rs", []), [], "a deleted file adds nothing")


class Classify(unittest.TestCase):
    def run_one(self, lint, path, line):
        found = cm.findings([message(lint, path, line)])
        return cm.classify(found, cm.added_lines(DIFF))

    def test_a_lint_of_the_base_on_a_line_it_wrote_is_not_fatal(self):
        fatal, base = self.run_one("clippy::doc_markdown", "layout/src/a.rs", 20)
        self.assertEqual((len(fatal), len(base)), (0, 1))

    def test_the_same_lint_on_a_line_this_branch_wrote_is_fatal(self):
        for line in (11, 13, 43):
            fatal, base = self.run_one("clippy::doc_markdown", "layout/src/a.rs", line)
            self.assertEqual((len(fatal), len(base)), (1, 0), line)

    def test_every_line_of_a_new_file_is_this_branchs(self):
        fatal, _ = self.run_one("clippy::too_long_first_doc_paragraph", "layout/src/new.rs", 3)
        self.assertEqual(len(fatal), 1)

    def test_a_lint_the_base_does_not_carry_is_fatal_wherever_it_stands(self):
        fatal, base = self.run_one("clippy::needless_pass_by_value", "layout/src/untouched.rs", 7)
        self.assertEqual((len(fatal), len(base)), (1, 0))

    def test_a_diagnostic_without_a_lint_name_is_fatal(self):
        found = cm.findings([message(None, "layout/src/untouched.rs", 7, "error")])
        fatal, _ = cm.classify(found, {})
        self.assertEqual(len(fatal), 1)

    def test_notes_and_non_json_lines_are_skipped(self):
        found = cm.findings(["   Compiling x v0.1", json.dumps({"reason": "compiler-artifact"}), message("clippy::x", "a.rs", 1, "note")])
        self.assertEqual(found, [])


if __name__ == "__main__":
    unittest.main()
