#!/usr/bin/env python3
"""Tests of the pure parts of AzCalendar's day-grid offset steps in scripts/ci/mobile_e2e.py (no device needed): which scroller is
the grid, where the grid opens, and which readings count as moved.   python3 -I scripts/ci/test_mobile_e2e_grid.py"""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import mobile_e2e as e  # noqa: E402


class GridScrollerTests(unittest.TestCase):
    def test_the_grid_is_the_scroller_with_the_tallest_content(self):
        states = [{"node_id": 7, "content_height": 300.0}, {"node_id": 115, "content_height": 1152.0}, {"node_id": 9, "content_height": 40.0}]
        self.assertEqual(e.grid_scroller(states)["node_id"], 115)

    def test_no_scroller_is_none(self):
        self.assertIsNone(e.grid_scroller([]))
        self.assertIsNone(e.grid_scroller(None))


class GridOpensAtTests(unittest.TestCase):
    def test_an_hour_before_now_on_the_hour(self):
        # 14:30 -> 13:00 at 48 dp an hour
        self.assertAlmostEqual(e.grid_opens_at(14 * 60 + 30, 48.0, 722.0), 13 * 48.0)

    def test_late_in_the_day_it_stops_at_the_end_of_the_range(self):
        # the emulator's 23:55 of run 47945363745: 22:00 would be 1056 dp, the range ends at 722.5
        self.assertAlmostEqual(e.grid_opens_at(23 * 60 + 55, 48.0, 722.476), 722.476)

    def test_after_midnight_it_opens_at_the_top(self):
        self.assertEqual(e.grid_opens_at(30, 48.0, 722.0), 0.0)


class OffsetDriftTests(unittest.TestCase):
    def test_equal_readings_did_not_move(self):
        first, moved = e.offset_drift([("a", 722.5), ("b", 722.5), ("c", 722.0)])
        self.assertEqual(first, 722.5)
        self.assertEqual(moved, [])

    def test_a_grid_that_went_back_to_midnight_is_named(self):
        first, moved = e.offset_drift([("start", 722.5), ("3 s", 722.5), ("6 s", 0.0)])
        self.assertEqual(first, 722.5)
        self.assertEqual(moved, [("6 s", 0.0)])

    def test_no_readings(self):
        self.assertEqual(e.offset_drift([]), (None, []))


if __name__ == "__main__":
    unittest.main()
