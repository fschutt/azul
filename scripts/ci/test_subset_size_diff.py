#!/usr/bin/env python3
"""Tests of scripts/ci/subset_size_diff.py: pure functions on small tables (python3 -I scripts/ci/test_subset_size_diff.py)."""
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import subset_size_diff as d  # noqa: E402


def row(text=0, rodata=0, data=0):
    return {"text": text, "rodata": rodata, "data": data}


class SubsetSizeDiff(unittest.TestCase):
    def test_total_adds_every_section(self):
        self.assertEqual(d.total(row(1, 2, 3)), 6)

    def test_diff_lists_changed_crates_largest_first_and_skips_equal(self):
        a = {"azul_core": 100, "serde": 50, "iroh": 0}
        b = {"azul_core": 100, "serde": 80, "azul_storage_sdk": 400}
        self.assertEqual(d.diff(a, b), [("azul_storage_sdk", 0, 400), ("serde", 50, 80)])

    def test_diff_sees_a_crate_that_only_a_has(self):
        self.assertEqual(d.diff({"x": 10}, {}), [("x", 10, 0)])

    def test_groups_by_prefix_with_dashes_as_underscores(self):
        self.assertEqual(d.group_of("azul-storage-sdk"), "storage")
        self.assertEqual(d.group_of("azul_core"), "engine")
        self.assertEqual(d.group_of("iroh_relay"), "net")
        self.assertEqual(d.group_of("some_unknown_crate"), "other")

    def test_by_group_sums_both_sides(self):
        groups = d.by_group({"azul_core": 5, "core": 7}, {"azul_core": 6, "azul_storage_sdk": 9})
        self.assertEqual(groups["engine"], (5, 6))
        self.assertEqual(groups["storage"], (0, 9))
        self.assertEqual(groups["std"], (7, 0))

    def test_rows_reads_the_chosen_column(self):
        data = {"owner": {"a": row(1, 1, 1)}, "defined": {"b": row(2)}}
        self.assertEqual(d.rows(data, "owner"), {"a": 3})
        self.assertEqual(d.rows(data, "defined"), {"b": 2})


if __name__ == "__main__":
    unittest.main()
