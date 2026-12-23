#!/usr/bin/env python3
"""Unit tests for tools_age.py. No network."""

import datetime
import json
import os
import pathlib
import subprocess
import tempfile
import unittest
from unittest import mock

import tools_age as mod

TOOLS = json.loads((mod.HERE / "tools.json").read_text())["tools"]
TABLE = json.loads((mod.HERE / "tools-age.json").read_text())
TODAY = datetime.date(2026, 12, 24)


def repository(folder, releases):
    """A repository with a tag for each (tag, day)."""
    git = lambda *a, **env: subprocess.run(["git", "-C", folder, *a], check=True, capture_output=True, env={**os.environ, **env})
    git("init", "-q")
    for tag, day in releases:
        when = f"{day}T12:00:00Z"
        git("-c", "user.name=t", "-c", "user.email=t@localhost", "commit", "-q", "--allow-empty", "-m", tag, GIT_COMMITTER_DATE=when, GIT_AUTHOR_DATE=when)
        git("tag", tag)
    return f"file://{folder}"


class ToolsAgeTest(unittest.TestCase):
    def test_every_tool_of_the_store_can_be_asked_for_or_says_why_not(self):
        found, unknown = mod.collect(TOOLS, TABLE)
        self.assertEqual(unknown, [])
        self.assertGreater(len(found), 90)
        self.assertEqual([key for key, p in found.items() if not mod.order(key[1]) or not ("git" in p or "listing" in p)], [])

    def test_a_library_that_is_built_in_is_asked_for_too(self):
        found, _ = mod.collect(TOOLS, TABLE)
        self.assertLessEqual({"curl", "git", "wget"}, set(found["OpenSSL", "3.5.10"]["tools"]))

    def test_a_tool_that_nobody_can_ask_for_is_said(self):
        rows = [{"name": "a", "get": "build", "source": {"url": "https://example.org/a.tar.gz"}}, {"name": "b", "get": "build"}, {"name": "c", "get": "no"}]
        _, unknown = mod.collect(rows, TABLE)
        self.assertEqual([line.split(":")[0] for line in unknown], ["a", "b"])

    def test_the_first_newer_release_of_the_line_counts(self):
        with tempfile.TemporaryDirectory() as folder:
            git = repository(folder, [("v1.2.0", "2026-01-01"), ("v1.2.1", "2026-03-01"), ("v1.2.2", "2026-12-20"), ("v1.10.0", "2026-12-22"), ("v2.0.0", "2026-12-23"), ("v1.2.9-rc1", "2026-02-01")])
            project = {"name": "a", "version": "1.2.0", "git": git, "tag": r"v(\d+\.\d+\.\d+)", "tools": ["a"]}
            self.assertEqual(mod.newer(project), [("1.2.1", "2026-03-01"), ("2.0.0", "2026-12-23")])
            self.assertEqual(mod.newer({**project, "line": "1.2"}), [("1.2.1", "2026-03-01"), ("1.2.2", "2026-12-20")])
            self.assertEqual(mod.newer({**project, "version": "2.0.0"}), [])
            self.assertEqual(mod.newer({**project, "version": "2.0.0", "tag": r"v\d+\.\d+\.(\d+)"}), [])
            say = lambda p, **k: [kind for kind, _ in mod.judge(p, set(), TODAY, k.get("days", 90), 7.0, 0)]
            self.assertEqual(say(project), ["BEHIND"])
            self.assertEqual(say({**project, "version": "1.2.1"}), [])
            self.assertEqual(say({**project, "version": "2.0.0", "line": "2", "line_ends": "2026-12-23"}), ["LINE ENDS"])
            self.assertEqual(say({**project, "git": git + "/none"}), ["UNKNOWN"])

    def test_a_listing_of_gnu_says_the_days(self):
        page = '<a href="sed-4.9.tar.gz">sed-4.9.tar.gz</a> 2022-11-06 10:00<br><a href="sed-4.10.tar.xz">sed-4.10.tar.xz</a> 2026-04-21 10:00<br><a href="sed-4.10.tar.xz.sig">sed-4.10.tar.xz.sig</a> 2026-04-21'
        project = mod.project_of("https://ftp.gnu.org/gnu/sed/sed-4.8.tar.xz", None, TABLE["projects"])
        with mock.patch.object(mod, "ask", return_value=page):
            self.assertEqual(mod.newer(project), [("4.9", "2022-11-06"), ("4.10", "2026-04-21")])
            self.assertEqual(mod.newer({**project, "version": "4.10"}), [])

    def test_an_advisory_counts_until_a_patch_of_the_row_mends_it(self):
        answer = json.dumps({"vulnerabilities": [{"cve": {"id": i, "metrics": {"cvssMetricV31": [{"cvssData": {"baseScore": s}}]}}} for i, s in (("CVE-1", 7.8), ("CVE-2", 5.0))]})
        table = {"mended": [{"id": "CVE-1", "tool": "a", "patch": "1.patch"}], "in_release": []}
        project = {"name": "a", "version": "1.0", "cpe": "x:a", "tools": ["a"]}
        with mock.patch.object(mod, "ask", return_value=answer), mock.patch.object(mod, "newer", return_value=[]):
            judged = lambda patches: mod.judge(project, mod.mended([{"name": "a", "patches": [{"file": f"p/{p}"} for p in patches]}], table), TODAY, 90, 7.0, 0)
            self.assertEqual(judged(["1.patch"]), [])
            self.assertIn("CVE-1 (7.8)", judged(["2.patch"])[0][1])
            self.assertNotIn("CVE-2", judged([])[0][1])
            table["in_release"] = [{"id": "CVE-1", "project": "a", "version": "1.0"}]
            self.assertEqual(judged([]), [])
            table["in_release"][0]["version"] = "0.9"
            self.assertEqual(len(judged([])), 1)

    def test_no_answer_is_said_and_is_no_all_right(self):
        project = {"name": "a", "version": "1.0", "cpe": "x:a", "tools": ["a"]}
        with mock.patch.object(mod, "ask", side_effect=OSError), mock.patch.object(mod, "newer", side_effect=OSError):
            self.assertEqual([kind for kind, _ in mod.judge(project, set(), TODAY, 90, 7.0, 0)], ["UNKNOWN", "UNKNOWN"])

    def test_every_mend_that_the_table_names_is_in_its_row(self):
        self.assertEqual(len(mod.mended(TOOLS, TABLE)), len(TABLE["mended"] + TABLE["in_release"]))


if __name__ == "__main__":
    unittest.main()
