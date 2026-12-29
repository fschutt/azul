"""Tests of ignore_dates.py: python3 -m unittest scripts/supply-chain/ignore_dates_test.py"""
import datetime
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import ignore_dates  # noqa: E402

DENY = '''
ignore = [
    # { id = "RUSTSEC-2020-0000", reason = "until 2020-01-01: a comment" },
    { id = "RUSTSEC-2026-0001", reason = "until 2027-03-29: a \\"quoted\\" word" },
    { id = "RUSTSEC-2026-0002", reason = "until 2027-04-30: unmaintained, no vulnerability" },
]
'''


class IgnoreDates(unittest.TestCase):
    def judged(self, text, day):
        return ignore_dates.judge("deny.toml", text, datetime.date.fromisoformat(day))

    def test_the_last_day_passes_and_the_next_one_does_not(self):
        self.assertEqual(self.judged(DENY, "2027-03-29"), ([], 2))
        found, ignores = self.judged(DENY, "2027-03-30")
        self.assertEqual((len(found), ignores), (1, 2))
        self.assertIn("RUSTSEC-2026-0001", found[0])

    def test_a_missing_date_and_one_that_does_not_read_are_findings(self):
        for reason in ("unmaintained, no vulnerability", "", "until March: x", "until 2027-02-30: x", "until 2027-03-29 x", "Until 2027-03-29: x"):
            found, _ = self.judged('{ id = "RUSTSEC-2026-0003", reason = "%s" }' % reason, "2026-12-29")
            self.assertEqual(len(found), 1, reason)

    def test_an_ignore_without_a_reason_is_a_finding(self):
        for line in ('    "RUSTSEC-2026-0003",', '    { id = "RUSTSEC-2026-0003" },'):
            found, ignores = self.judged("ignore = [\n%s\n]\n" % line, "2026-12-29")
            self.assertEqual((len(found), ignores), (1, 1), line)

    def test_the_ignores_of_the_repository_are_read(self):
        for name in ("deny.toml", "iso/deny.toml", "iso/azworker/token/deny.toml", "iso/azworker/watcher/deny.toml"):
            text = (ignore_dates.ROOT / name).read_text(encoding="utf-8")
            found, ignores = self.judged(text, "2026-12-29")
            lines = [line for line in text.splitlines() if line.strip().startswith("{ id =")]
            self.assertEqual((found, ignores), ([], len(lines)), name)


if __name__ == "__main__":
    unittest.main()
