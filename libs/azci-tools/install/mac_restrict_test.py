#!/usr/bin/env python3
"""python3 mac_restrict_test.py: the flag is set in an ad hoc signature only, and read back from the bytes."""

import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest

import mac_restrict as tool

HERE = pathlib.Path(__file__).resolve().parent


def program(flags=0x20002, cms=0):
    """A small Mach-O of arm64 with a signature and nothing else."""
    directory = struct.pack(">IIII", tool.DIRECTORY, 16, 0x20400, flags)
    blobs = [(0, directory)] + ([(0x10000, struct.pack(">II", tool.CMS, 8 + cms) + bytes(cms))] if cms is not None else [])
    index, body, at = b"", b"", 12 + 8 * len(blobs)
    for kind, blob in blobs:
        index += struct.pack(">II", kind, at + len(body))
        body += blob
    blob = struct.pack(">III", tool.SUPERBLOB, at + len(body), len(blobs)) + index + body
    head = struct.pack("<IIIIIIII", tool.THIN_64, 0x0100000C, 0, 2, 2, 24 + 16, 0, 0)
    commands = struct.pack("<II16x", 0x1B, 24) + struct.pack("<IIII", tool.LC_CODE_SIGNATURE, 16, 72, len(blob))
    return head + commands + blob


class Restrict(unittest.TestCase):
    def test_the_flag_is_set_and_nothing_else_changes(self):
        for cms in (None, 0):
            before = program(cms=cms)
            self.assertFalse(tool.has_it(before))
            after = tool.sign(before)
            self.assertTrue(tool.has_it(after))
            self.assertEqual(sum(a != b for a, b in zip(before, after)), 2)
            self.assertEqual(tool.number(after, tool.signature(after, 0)[0][0] + 12), 0x802)
            self.assertEqual(tool.sign(after), after)

    def test_every_processor_of_a_file_needs_it(self):
        one, other = tool.sign(program()), program()
        two = struct.pack(">IIIIIIIIIIII", tool.FAT, 2, 0x0100000C, 0, 48, len(one), 0, 0x01000007, 0, 48 + len(one), len(other), 0) + one + other
        self.assertFalse(tool.has_it(two))
        self.assertTrue(tool.has_it(tool.sign(two)))

    def test_a_certificate_and_a_strange_file_are_refused(self):
        for bad in (program(cms=100), program(flags=0x10000), b"\x7fELF" + bytes(60), program()[:70], b""):
            with self.assertRaises(tool.Strange):
                tool.sign(bad)

    def test_the_command_says_it_by_its_code(self):
        with tempfile.TemporaryDirectory() as folder:
            file = pathlib.Path(folder) / "azci"
            file.write_bytes(program())
            run = lambda word: subprocess.run([sys.executable, HERE / "mac_restrict.py", word, file], capture_output=True).returncode
            self.assertEqual([run("check"), run("sign"), run("check")], [1, 0, 0])


if __name__ == "__main__":
    unittest.main()
