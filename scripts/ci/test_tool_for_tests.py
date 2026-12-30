#!/usr/bin/env python3
"""Tests of scripts/ci/tool_for_tests.py with an archive that the test makes itself. No network.

    python3 -I scripts/ci/test_tool_for_tests.py"""
import hashlib, io, pathlib, platform, subprocess, sys, tarfile, tempfile, unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import tool_for_tests  # noqa: E402


class Tools(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name).resolve()
        with tarfile.open(self.root / "tool.tar.xz", "w:xz") as tar:
            info = tarfile.TarInfo("tool-1/tool")
            info.size, info.mode = 4, 0o755
            tar.addfile(info, io.BytesIO(b"good"))
        self.into = self.root / "into"

    def ask(self, sha256, system=f"{platform.machine()}-{platform.system().lower()}"):
        (self.root / "list").write_text(f"# a list\ntool | 1 | {system} | {(self.root / 'tool.tar.xz').as_uri()} | {sha256} | tool-1 | a test\n")
        return subprocess.run([sys.executable, "-I", str(HERE / "tool_for_tests.py"), "tool", "--into", str(self.into), "--list", str(self.root / "list")],
                              capture_output=True, text=True)

    def sha256(self):
        return hashlib.sha256((self.root / "tool.tar.xz").read_bytes()).hexdigest()

    def test_the_program_of_the_list_is_unpacked(self):
        done = self.ask(self.sha256())
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual((pathlib.Path(done.stdout.strip()) / "tool").read_bytes(), b"good")

    def test_another_file_is_refused_and_not_unpacked(self):
        done = self.ask("0" * 64)
        self.assertEqual((done.returncode, done.stdout), (1, ""))
        self.assertIn("Nothing was unpacked", done.stderr)
        self.assertEqual(list(self.into.iterdir()), [])

    def test_what_an_earlier_run_left_is_not_trusted(self):
        first = pathlib.Path(self.ask(self.sha256()).stdout.strip())
        (first / "tool").write_bytes(b"evil")
        (self.into / "tool.tar.xz").write_bytes(b"evil")
        again = pathlib.Path(self.ask(self.sha256()).stdout.strip())
        self.assertEqual((again / "tool").read_bytes(), b"good")

    def test_a_system_that_the_list_does_not_have_is_an_answer(self):
        done = self.ask(self.sha256(), system="another-system")
        self.assertEqual(done.returncode, 2)
        self.assertIn("has no tool for", done.stderr)

    def test_every_row_of_our_list_is_whole(self):
        for row in tool_for_tests.rows(tool_for_tests.LIST):
            self.assertRegex(row["sha256"], r"^[0-9a-f]{64}$")
            self.assertTrue(row["address"].startswith("https://"), row)


if __name__ == "__main__":
    unittest.main()
