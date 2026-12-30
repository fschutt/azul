"""Test of `harness.clean`: it takes a sandbox away, and nothing changes behind a link that a scenario left in it."""
import os
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from synchaos import harness


class Clean(unittest.TestCase):
    def test_a_folder_behind_a_link_keeps_its_rights_and_its_files(self):
        with tempfile.TemporaryDirectory() as d:
            person, top = pathlib.Path(d, "person"), pathlib.Path(d, "sandbox")
            person.mkdir()
            (person / "letter.txt").write_text("x")
            person.chmod(0o700)
            top.mkdir()
            (top / "link").symlink_to(person)
            (top / "locked").mkdir()
            (top / "locked" / "f").write_text("x")
            (top / "locked").chmod(0o500)
            harness.clean(str(top))
            self.assertFalse(os.path.lexists(top))
            self.assertEqual(person.stat().st_mode & 0o777, 0o700)
            self.assertEqual((person / "letter.txt").read_text(), "x")


if __name__ == "__main__":
    unittest.main()
