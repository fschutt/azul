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
mod.PAUSE = 0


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
        found, unknown, left_out = mod.collect(TOOLS, TABLE)
        self.assertEqual(unknown, [])
        self.assertTrue(any(line.startswith("gpg-sign (") for line in left_out) and any(line.startswith("Info-ZIP (") for line in left_out), left_out)
        self.assertGreater(len(found), 90)
        self.assertEqual([key for key, p in found.items() if not mod.order(key[1]) or not {"git", "listing", "registry"} & set(p)], [])

    def test_a_library_that_is_built_in_is_asked_for_too(self):
        found, _, _ = mod.collect(TOOLS, TABLE)
        self.assertLessEqual({"curl", "git", "wget"}, set(found["OpenSSL", "3.5.10"]["tools"]))

    def test_a_tool_that_nobody_can_ask_for_is_said(self):
        rows = [{"name": "a", "get": "build", "source": {"url": "https://example.org/a.tar.gz"}}, {"name": "b", "get": "build"}, {"name": "c", "get": "no"}]
        _, unknown, _ = mod.collect(rows, TABLE)
        self.assertEqual([line.split(":")[0] for line in unknown], ["a", "b"])

    def test_the_first_newer_release_of_the_line_counts(self):
        with tempfile.TemporaryDirectory() as folder:
            git = repository(folder, [("v1.2.0", "2026-01-01"), ("v1.2.1", "2026-03-01"), ("v1.2.2", "2026-12-20"), ("v1.10.0", "2026-12-22"), ("v2.0.0", "2026-12-23"), ("v1.2.9-rc1", "2026-02-01")])
            project = {"name": "a", "version": "1.2.0", "git": git, "tag": r"v(\d+\.\d+\.\d+)", "tools": ["a"]}
            self.assertEqual(mod.newer(project), [("1.2.1", "2026-03-01"), ("2.0.0", "2026-12-23")])
            self.assertEqual(mod.newer({**project, "line": "1.2"}), [("1.2.1", "2026-03-01"), ("1.2.2", "2026-12-20")])
            self.assertEqual(mod.newer({**project, "version": "2.0.0"}), [])
            say = lambda p, **k: [kind for kind, _ in mod.judge(p, set(), TODAY, k.get("days", 90), 7.0) if kind != "NO NAME"]
            self.assertEqual(say(project), ["BEHIND"])
            self.assertEqual(say({**project, "version": "1.2.1"}), [])
            self.assertEqual(say({**project, "version": "2.0.0", "line": "2", "line_ends": "2026-12-23"}), ["LINE ENDS"])
            self.assertEqual(say({**project, "git": git + "/none"}), ["UNKNOWN"])
            # nothing found is not nothing newer
            self.assertEqual(say({**project, "tag": r"release-(\d+)"}), ["UNKNOWN"])
            self.assertEqual(say({**project, "line": "3"}), ["UNKNOWN"])
            self.assertEqual(say({**project, "version": "3.0.1", "line": "3"}), ["UNKNOWN"])
            # releases of the line are shown, and ours is not among them: the list stopped before it
            self.assertEqual(say({**project, "version": "1.2.7", "line": "1.2"}), ["UNKNOWN"])
            self.assertEqual(say({**project, "version": "1.2.7", "line": "1.2", "no_release": "why"}), [])

    def test_a_listing_of_gnu_says_the_days(self):
        page = '<a href="sed-4.8.tar.gz">sed-4.8.tar.gz</a> 2020-01-14 10:00<br><a href="sed-4.9.tar.gz">sed-4.9.tar.gz</a> 2022-11-06 10:00<br><a href="sed-4.10.tar.xz">sed-4.10.tar.xz</a> 2026-04-21 10:00<br><a href="sed-4.10.tar.xz.sig">sed-4.10.tar.xz.sig</a> 2026-04-21'
        project = mod.project_of("https://ftp.gnu.org/gnu/sed/sed-4.8.tar.xz", None, TABLE["projects"])
        with mock.patch.object(mod, "ask", return_value=page):
            self.assertEqual(mod.newer(project), [("4.9", "2022-11-06"), ("4.10", "2026-04-21")])
            self.assertEqual(mod.newer({**project, "version": "4.10"}), [])
        with mock.patch.object(mod, "ask", return_value="<html>we have moved</html>"), self.assertRaises(ValueError):
            mod.newer(project)

    def test_a_package_of_the_registry_has_its_days_there(self):
        answer = json.dumps({"data": {"getPackage": {"versions": [{"version": v, "createdAt": d + "T10:00:00Z"} for v, d in (("0.3.0", "2026-12-20"), ("0.2.5", "2026-09-30"), ("0.0.0-f57f970", "2026-04-02"))]}}})
        project = {"name": "a", "version": "0.2.5", "registry": "a/a", "tools": ["a"]}
        with mock.patch.object(mod, "ask", return_value=answer):
            self.assertEqual(mod.newer(project), [("0.3.0", "2026-12-20")])
        with mock.patch.object(mod, "ask", return_value='{"data": {"getPackage": null}}'):
            self.assertEqual([kind for kind, _ in mod.judge(project, set(), TODAY, 90, 7.0)], ["UNKNOWN", "NO NAME"])

    def test_an_advisory_counts_until_a_patch_of_the_row_mends_it(self):
        answer = json.dumps({"vulnerabilities": [{"cve": {"id": i, "metrics": {"cvssMetricV31": [{"cvssData": {"baseScore": s}}]}}} for i, s in (("CVE-1", 7.8), ("CVE-2", 5.0))]})
        no_score = json.dumps({"vulnerabilities": [{"cve": {"id": "CVE-3", "metrics": {}}}]})
        table = {"mended": [{"id": "CVE-1", "tool": "a", "patch": "1.patch"}], "in_release": []}
        project = {"name": "a", "version": "1.0", "cpe": "x:a", "tools": ["a"]}
        with mock.patch.object(mod, "ask", return_value=answer), mock.patch.object(mod, "newer", return_value=[]):
            judged = lambda patches: mod.judge(project, mod.mended([{"name": "a", "patches": [{"file": f"p/{p}"} for p in patches]}], table), TODAY, 90, 7.0)
            self.assertEqual(judged(["1.patch"]), [])
            self.assertIn("CVE-1 (7.8)", judged(["2.patch"])[0][1])
            self.assertNotIn("CVE-2", judged([])[0][1])
            table["in_release"] = [{"id": "CVE-1", "project": "a", "version": "1.0"}]
            self.assertEqual(judged([]), [])
            table["in_release"][0]["version"] = "0.9"
            self.assertEqual(len(judged([])), 1)
            with mock.patch.object(mod, "ask", return_value=no_score):
                self.assertIn("CVE-3 (no score yet)", judged([])[0][1])

    def test_a_number_behind_a_dash_is_a_part_of_the_version_only_where_the_table_says_so(self):
        for more, asked in (({}, "cpe:2.3:a:x:a:9.9:37:*"), ({"cpe_whole": True}, "cpe:2.3:a:x:a:9.9-37:*:*")):
            with mock.patch.object(mod, "ask", return_value='{"vulnerabilities": [{"cve": {"id": "CVE-1"}}]}') as ask:
                mod.advisories({"name": "a", "version": "9.9-37", "cpe": "x:a", **more}, 7.0)
            self.assertIn(asked, mod.urllib.parse.unquote(ask.call_args.args[0]))
        self.assertTrue(next(p for p in TABLE["projects"] if p["name"] == "ImageMagick")["cpe_whole"])

    def test_a_program_that_nvd_does_not_know_is_named(self):
        project = {"name": "a", "version": "1.0", "cpe": "x:a", "tools": ["a"]}
        for total, said in ((0, [("NO NAME", "a")]), (3, [])):
            answers = ['{"vulnerabilities": []}', json.dumps({"totalResults": total})]
            with mock.patch.object(mod, "ask", side_effect=answers), mock.patch.object(mod, "newer", return_value=[]):
                self.assertEqual(mod.judge(project, set(), TODAY, 90, 7.0), said)

    def test_an_answer_that_breaks_off_is_no_answer(self):
        with mock.patch.object(mod.urllib.request, "urlopen", side_effect=mod.http.client.IncompleteRead(b"")), mock.patch.object(mod.time, "sleep"), self.assertRaises(OSError):
            mod.ask("https://example.org")

    def test_no_answer_is_said_and_is_no_all_right(self):
        project = {"name": "a", "version": "1.0", "cpe": "x:a", "tools": ["a"]}
        with mock.patch.object(mod, "ask", side_effect=OSError), mock.patch.object(mod, "newer", side_effect=OSError):
            self.assertEqual([kind for kind, _ in mod.judge(project, set(), TODAY, 90, 7.0)], ["UNKNOWN", "UNKNOWN"])

    def test_json_says_what_was_not_asked(self):
        with mock.patch.object(mod, "judge", return_value=[("NO NAME", "a")]), mock.patch("builtins.print") as said:
            self.assertEqual(mod.main(["--json", "--strict"]), 0)
        report = json.loads(said.call_args.args[0])
        self.assertEqual((report["asked"], set(report)), (len(report["lines"]), {"asked", "lines", "lines_without_an_end", "not_asked"}))
        self.assertTrue(any(line.startswith("gpg-sign (") for line in report["not_asked"]))

    def test_every_mend_that_the_table_names_is_in_its_row(self):
        self.assertEqual(len(mod.mended(TOOLS, TABLE)), len(TABLE["mended"] + TABLE["in_release"]))


if __name__ == "__main__":
    unittest.main()
