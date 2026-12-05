#!/usr/bin/env python3
"""Tests of scripts/check_documented_downloads.py on a small site tree.

    python3 scripts/test_check_documented_downloads.py        (standard library only)
"""
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SCRIPT = HERE / "check_documented_downloads.py"
V = "0.2.0"
GH = f"https://github.com/fschutt/azul/releases/download/{V}"


class Site(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = pathlib.Path(self.tmp.name)
        self.release = self.root / "site" / "ui" / "release" / V
        self.release.mkdir(parents=True)
        (self.root / "assets.txt").write_text("azul-go-0.2.0.tar.gz\nazul.js\n", encoding="utf-8")

    def tearDown(self):
        self.tmp.cleanup()

    def page(self, name, text):
        path = self.root / "site" / "ui" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def run_check(self, *extra):
        done = subprocess.run(
            [sys.executable, str(SCRIPT), str(self.root / "site"), str(self.root / "assets.txt"), V, *extra],
            capture_output=True, text=True,
        )
        return done.returncode, done.stdout + done.stderr

    def test_a_release_url_with_an_asset_and_a_pages_url_with_a_file_pass(self):
        (self.release / "libazul.so").write_text("x")
        self.page(f"release/{V}/api.json",
                  f'"curl -LO {GH}/azul-go-$VERSION.tar.gz" "curl -O $HOSTNAME/ui/release/$VERSION/libazul.so"')
        code, out = self.run_check()
        self.assertEqual(code, 0, out)
        self.assertIn("2 documented downloads checked", out)

    def test_a_release_url_without_an_asset_fails(self):
        self.page(f"release/{V}/api.json", f'"curl -LO {GH}/azul-zig-$VERSION.tar.gz"')
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        self.assertIn("azul-zig-0.2.0.tar.gz is documented on release", out)

    def test_a_pages_url_without_a_file_fails_or_warns(self):
        self.page("guide/hello-world/go.html", f"<code>curl -O https://azul.rs/ui/release/{V}/azul.js</code>")
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        code, out = self.run_check("--pages-missing", "warn")
        self.assertEqual(code, 0, out)
        self.assertIn("::warning::azul.js is documented on pages", out)

    def test_a_missing_asset_is_a_warning_when_asked(self):
        self.page(f"release/{V}/api.json", f'"curl -LO {GH}/azul-zig-$VERSION.tar.gz"')
        code, out = self.run_check("--release-missing", "warn")
        self.assertEqual(code, 0, out)
        self.assertIn("::warning::azul-zig-0.2.0.tar.gz", out)

    def test_a_site_without_a_single_download_fails(self):
        code, out = self.run_check()
        self.assertEqual(code, 1, out)
        self.assertIn("found no documented download", out)


if __name__ == "__main__":
    unittest.main(verbosity=2)
