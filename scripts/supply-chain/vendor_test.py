#!/usr/bin/env python3
"""python3 scripts/supply-chain/vendor_test.py"""
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import sc_common as sc
import vendor

ENGINE = "https://github.com/example/engine"


def package(name, version, rev=None):
    source = f'source = "git+{ENGINE}?rev={rev}#{rev}"\n' if rev else 'source = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "00"\n'
    return f'[[package]]\nname = "{name}"\nversion = "{version}"\n{source}\n'


class Test(unittest.TestCase):
    def test_one_version_from_two_commits_is_found_and_nothing_else(self):
        a, b = "a" * 40, "b" * 40
        self.assertEqual(vendor.double([package("vm", "7.6.0", a) + package("fs", "0.7.0", a) + package("serde", "1.0.0")]), {})
        self.assertEqual(vendor.double([package("vm", "7.6.0", a) + package("vm", "7.7.0", b)]), {}, "two versions are two folders")
        self.assertEqual(vendor.double([package("vm", "7.6.0", b) + package("vm", "7.6.0", a)]), {ENGINE: [a, b]})
        self.assertEqual(vendor.double([package("vm", "7.6.0", a), package("vm", "7.6.0", b)]), {ENGINE: [a, b]}, "also in two locks")

    def test_a_package_that_the_lock_does_not_name_is_found(self):
        a, b = "a" * 40, "b" * 40
        both = package("vm", "7.6.0", a) + package("vm", "7.6.0", b) + package("serde", "1.0.0")
        self.assertEqual(vendor.added(both, package("vm", "7.6.0", a) + package("serde", "1.0.0")), [], "a round takes the other commit away")
        for other in (package("serde", "1.0.1"), package("evil", "1.0.0"), package("serde", "1.0.0").replace("00", "11"), package("vm", "7.6.0", "c" * 40)):
            self.assertEqual(len(vendor.added(both, both + other)), 1, other)

    def test_the_gates_read_the_crates_of_both_commits_under_their_own_name(self):
        with tempfile.TemporaryDirectory() as folder:
            for name in ("vm-7.6.0", "vm-7.6.0@bbbbbbbbbbbb"):
                (pathlib.Path(folder) / name).mkdir()
            self.assertEqual([(c.name, c.version) for c in sc.walk_vendor(pathlib.Path(folder))], [("vm", "7.6.0")] * 2)


if __name__ == "__main__":
    unittest.main()
