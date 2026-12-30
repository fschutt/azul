#!/usr/bin/env python3
"""make_test.py: which crates the notice names (make.py). Needs no cargo and no network.

    python3 libs/azci-tools/install/licences/make_test.py"""
import os
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import make  # noqa: E402


class Rows(unittest.TestCase):
    def setUp(self):
        self.folder = tempfile.TemporaryDirectory()
        self.addCleanup(self.folder.cleanup)

    def crate(self, name, licence, licence_file=None, text=None):
        """One entry of `cargo metadata`, with its folder on the disk."""
        folder = pathlib.Path(self.folder.name, name)
        folder.mkdir()
        if text is not None:
            (folder / "LICENSE").write_text(text, encoding="utf-8")
        return {"id": name, "name": name, "version": "1.0.0", "license": licence, "license_file": licence_file, "repository": "https://example.org/program",
                "manifest_path": str(folder / "Cargo.toml"), "authors": []}

    def rows(self, crates, own, wanted=None):
        known = {"packages": crates, "workspace_members": own}
        return list(make.rows_of(known, {(name, "v1.0.0") for name in wanted or [crate["name"] for crate in crates]}))

    def test_a_crate_of_the_workspace_with_a_licence_file_of_its_own_is_named(self):
        busl = "Parameters\nLicensor: Somebody\n\nBusiness Source License 1.1\n\nTerms"
        crates = [self.crate("program", "MIT", text="MIT License"), self.crate("program-compiler", None, "LICENSE", busl)]
        self.assertEqual(self.rows(crates, ["program", "program-compiler"]),
                         [("program-compiler", "1.0.0", "BUSL-1.1", "https://example.org/program", [busl])])

    def test_a_crate_that_is_not_linked_is_not_named(self):
        crates = [self.crate("program", "MIT"), self.crate("program-compiler", None, "LICENSE", "Business Source License 1.1")]
        self.assertEqual(self.rows(crates, ["program", "program-compiler"], ["program"]), [])

    def test_a_crate_of_somebody_else_is_named_with_its_page(self):
        self.assertEqual(self.rows([self.crate("other", "MIT", text="MIT License")], []),
                         [("other", "1.0.0", "MIT", "https://crates.io/crates/other/1.0.0", ["MIT License"])])

    def test_a_licence_nobody_knows_ends_it(self):
        with self.assertRaises(SystemExit):
            self.rows([self.crate("other", "Strange-1.0")], [])


if __name__ == "__main__":
    unittest.main()
