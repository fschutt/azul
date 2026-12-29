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
    { id = "RUSTSEC-2026-0002", reason = "unmaintained, no vulnerability" },
]
'''


class IgnoreDates(unittest.TestCase):
    def judged(self, text, day):
        return ignore_dates.judge("deny.toml", text, datetime.date.fromisoformat(day))

    def test_the_last_day_passes_and_the_next_one_does_not(self):
        self.assertEqual(self.judged(DENY, "2027-03-29"), ([], 1, 1))
        found, dated, undated = self.judged(DENY, "2027-03-30")
        self.assertEqual((len(found), dated, undated), (1, 1, 1))
        self.assertIn("RUSTSEC-2026-0001", found[0])

    def test_a_date_that_does_not_read_is_a_finding(self):
        for reason in ("until March: x", "until 2027-02-30: x", "until 2027-03-29 x", "Until 2027-03-29: x"):
            found, _, _ = self.judged('{ id = "RUSTSEC-2026-0003", reason = "%s" }' % reason, "2026-12-29")
            self.assertEqual(len(found), 1, reason)

    def test_the_ignores_of_the_repository_are_read(self):
        for name in ("deny.toml", "iso/deny.toml", "iso/azworker/token/deny.toml", "iso/azworker/watcher/deny.toml"):
            text = (ignore_dates.ROOT / name).read_text(encoding="utf-8")
            _, dated, undated = self.judged(text, "2026-12-29")
            lines = [line for line in text.splitlines() if line.strip().startswith("{ id =")]
            self.assertEqual(dated + undated, len(lines), name)
            self.assertGreater(dated, 0, name)


if __name__ == "__main__":
    unittest.main()
