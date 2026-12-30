"""Tests of scripts/own_folder.py: a folder of a person stays, a folder of the script is made new."""
import pathlib
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import own_folder


class OwnFolder(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.d = pathlib.Path(folder.name)

    def test_the_second_run_begins_with_an_empty_folder(self):
        logs = self.d / "a" / "logs"
        own_folder.make_new(logs)
        (logs / "old.txt").write_text("x")
        own_folder.make_new(logs)
        self.assertEqual([p.name for p in logs.iterdir()], [own_folder.MARK])

    def test_an_empty_folder_of_a_person_is_taken(self):
        (self.d / "logs").mkdir()
        own_folder.make_new(self.d / "logs")
        self.assertTrue((self.d / "logs" / own_folder.MARK).is_file())

    def test_a_folder_with_files_of_a_person_is_refused_and_stays(self):
        letter = self.d / "Documents" / "letter.txt"
        letter.parent.mkdir()
        letter.write_text("x")
        with self.assertRaises(SystemExit):
            own_folder.make_new(letter.parent)
        self.assertEqual(letter.read_text(), "x")

    def test_a_link_to_a_folder_of_a_script_is_refused(self):
        own_folder.make_new(self.d / "real")
        (self.d / "link").symlink_to(self.d / "real")
        with self.assertRaises(SystemExit):
            own_folder.make_new(self.d / "link")
        self.assertTrue((self.d / "real" / own_folder.MARK).is_file())

    def test_a_file_is_refused(self):
        (self.d / "file").write_text("x")
        with self.assertRaises(SystemExit):
            own_folder.make_new(self.d / "file")
        self.assertEqual((self.d / "file").read_text(), "x")


if __name__ == "__main__":
    unittest.main()
