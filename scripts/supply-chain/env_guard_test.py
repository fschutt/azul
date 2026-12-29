#!/usr/bin/env python3
"""Tests of the exceptions of env_guard.py.

    python3 -m unittest scripts/supply-chain/env_guard_test.py

No network: each test writes a vendor tree of one crate, and cargo reads its manifest.
"""
from __future__ import annotations

import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import env_guard as eg  # noqa: E402

FLAG = "AWS_LC_RS_DISABLE_SLOW_TESTS"


class Exceptions(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        (self.dir / "workflows").mkdir()

    def run_guard(self, crate: str, variable: str, exceptions: str | None) -> tuple[int, str]:
        root = self.dir / "vendor" / f"{crate}-1.0.0"
        root.mkdir(parents=True)
        (root / "Cargo.toml").write_text(f'[package]\nname = "{crate}"\nversion = "1.0.0"\nbuild = "build.rs"\n')
        (root / "src").mkdir()
        (root / "src" / "lib.rs").write_text("")
        (root / "build.rs").write_text(f'fn main() {{ let _ = std::env::var("{variable}"); }}\n')
        args = ["env_guard.py", "--vendor", str(self.dir / "vendor"), "--workflows", str(self.dir / "workflows"), "--no-build-deps"]
        if exceptions is not None:
            (self.dir / "exceptions.txt").write_text(exceptions)
            args += ["--exceptions", str(self.dir / "exceptions.txt")]
        out = io.StringIO()
        with mock.patch.object(sys, "argv", args), contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            return eg.main(), out.getvalue()

    def test_a_read_that_looks_like_a_credential_is_red_without_an_exception(self):
        code, text = self.run_guard("aws-lc-rs", FLAG, None)
        self.assertEqual(code, 1, text)
        self.assertIn(FLAG, text)

    def test_an_exception_holds_for_its_crate_and_its_variable(self):
        code, text = self.run_guard("aws-lc-rs", FLAG, f"# a comment\naws-lc-rs {FLAG} a flag\n")
        self.assertEqual(code, 0, text)

    def test_the_same_variable_in_another_crate_stays_red(self):
        self.assertEqual(self.run_guard("evil", FLAG, f"aws-lc-rs {FLAG} a flag\n")[0], 1)

    def test_another_variable_of_the_same_crate_stays_red(self):
        self.assertEqual(self.run_guard("aws-lc-rs", "AWS_SECRET_ACCESS_KEY", f"aws-lc-rs {FLAG} a flag\n")[0], 1)

    def test_a_secret_of_the_workflows_cannot_be_excepted(self):
        (self.dir / "workflows" / "ci.yml").write_text(f"env:\n  {FLAG}: ${{{{ secrets.{FLAG} }}}}\n")
        self.assertEqual(self.run_guard("aws-lc-rs", FLAG, f"aws-lc-rs {FLAG} a flag\n")[0], 1)

    def test_an_exception_without_a_reason_stops_the_gate(self):
        with self.assertRaises(SystemExit) as stop:
            self.run_guard("aws-lc-rs", FLAG, f"aws-lc-rs {FLAG}\n")
        self.assertNotIn(stop.exception.code, (0, None))

    def test_the_list_of_the_repository_can_be_read(self):
        self.assertTrue(eg.load_exceptions(HERE / "env-exceptions.txt"))


if __name__ == "__main__":
    unittest.main()
