"""python3 -m unittest libs/deliver/test_server_binaries.py: a list of a release is written only when two hosts made the same bytes."""

import hashlib
import importlib.util
import pathlib
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
SPEC = importlib.util.spec_from_file_location("server_binaries", HERE / "server_binaries.py")
LIST = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(LIST)


class TwoHosts(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        root = pathlib.Path(self.temp.name)
        self.folder, self.second = root / "out", root / "second.txt"
        self.folder.mkdir()
        lines = [f"commit {'a' * 40}", "version 0.5.0", "rustc 1.100.1"]
        for target in LIST.TARGETS:
            data = target.encode() * 50
            (self.folder / f"azdrive-{target}").write_bytes(data)
            lines.append(f"file azdrive-{target} {hashlib.sha256(data).hexdigest()} {len(data)}")
        self.text = "\n".join(lines) + "\n"
        (self.folder / "built.txt").write_text(self.text)
        self.second.write_text(self.text)

    def refused(self, second):
        with self.assertRaises(LIST.Refused):
            LIST.make(self.folder, second)

    def test_equal_builds_give_a_published_list_and_one_host_gives_a_local_one(self):
        made = LIST.make(self.folder, self.second)
        self.assertEqual((made["published"], [b["target"] for b in made["binaries"]]), (True, list(LIST.TARGETS)))
        self.assertTrue(all(b["url"].endswith(f"/server-tools-0.5.0/azdrive-{b['target']}") and "local_path" not in b for b in made["binaries"]))
        local = LIST.make(self.folder, None)
        self.assertEqual((local["published"], {b["url"] for b in local["binaries"]}), (False, {""}))

    def test_a_difference_between_the_hosts_or_another_file_gives_none(self):
        self.refused(self.folder / "built.txt")
        for old, new in (("a" * 40, "b" * 40), ("version 0.5.0", "version 0.5.1"), (" 1300\n", " 1301\n"), ("azdrive-aarch64", "azproxy-aarch64")):
            self.assertIn(old, self.text)
            self.second.write_text(self.text.replace(old, new))
            self.refused(self.second)
        self.second.write_text(self.text)
        (self.folder / f"azdrive-{LIST.TARGETS[0]}").write_bytes(b"other")
        self.refused(self.second)


if __name__ == "__main__":
    unittest.main()
