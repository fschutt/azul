#!/usr/bin/env python3
"""Tests of windows_imports.py with small programs that are made here."""
import contextlib
import io
import pathlib
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import windows_imports  # noqa: E402

START = 0x1000          # where the one part of the program lies in memory
RAW = 0x400             # and in the file


def program(imports, load_flag=None, bits=64):
    """A Windows program without code: `imports` is {library: [functions]}, a number stands for a function that is asked for by its number."""
    wide = bits == 64
    entry, by_number, header = ("<Q", 1 << 63, 112) if wide else ("<I", 1 << 31, 96)
    part = bytearray(20 * (len(imports) + 1))

    def add(data):
        while len(part) % 8:
            part.append(0)
        part.extend(data)
        return START + len(part) - len(data)

    for index, (library, functions) in enumerate(imports.items()):
        names = [by_number | f if isinstance(f, int) else add(b"\0\0" + f.encode() + b"\0") for f in functions]
        table = add(b"".join(struct.pack(entry, n) for n in [*names, 0]))
        struct.pack_into("<IIIII", part, 20 * index, table, 0, 0, add(library.encode() + b"\0"), table)
    config = 0
    if load_flag is not None:
        place = 0x4E if wide else 0x36
        config = add(struct.pack("<I", 0x70) + bytes(place - 4) + struct.pack("<H", load_flag) + bytes(0x70 - place - 2))
    directories = [(START, len(part)) if index == 1 and imports else (config, 0x70) if index == 10 and config else (0, 0) for index in range(16)]
    optional = struct.pack("<H", 0x20B if wide else 0x10B) + bytes(header - 6) + struct.pack("<I", 16) + b"".join(struct.pack("<II", *d) for d in directories)
    head = b"MZ" + bytes(0x3A) + struct.pack("<I", 0x40) + b"PE\0\0" + struct.pack("<HHIIIHH", 0x8664, 1, 0, 0, 0, len(optional), 0) + optional
    head += b".rdata\0\0" + struct.pack("<IIII", len(part), START, len(part), RAW) + bytes(16)
    return head + bytes(RAW - len(head)) + bytes(part)


class ImportsTest(unittest.TestCase):
    def check(self, data, *options):
        """(exit code, what was printed) for one program."""
        with tempfile.TemporaryDirectory() as folder:
            path = pathlib.Path(folder) / "x.exe"
            path.write_bytes(data)
            with contextlib.redirect_stdout(io.StringIO()) as printed:
                code = windows_imports.main([*options, str(path)])
        return code, printed.getvalue()

    def test_a_program_that_needs_only_what_windows_keeps_in_its_list_is_good(self):
        for bits in (32, 64):
            code, said = self.check(program({"KERNEL32.dll": ["ExitProcess"], "api-ms-win-core-synch-l1-2-0.dll": ["WaitOnAddress"], "WS2_32.dll": [115]}, bits=bits))
            self.assertEqual(code, 0, said)
            self.assertIn("has no /DEPENDENTLOADFLAG", said)

    def test_another_library_is_named_with_the_functions_that_are_taken_from_it(self):
        for bits in (32, 64):
            code, said = self.check(program({"KERNEL32.dll": ["ExitProcess"], "bcrypt.dll": ["BCryptGenRandom", 7]}, bits=bits))
            self.assertEqual(code, 1)
            self.assertIn("  bcrypt.dll: #7, BCryptGenRandom", said)
            self.assertNotIn("KERNEL32", said)

    def test_the_word_of_the_linker_counts_only_when_it_is_asked_for_and_says_system32(self):
        list_of_an_app = {"dwmapi.dll": ["DwmFlush"]}
        for bits in (32, 64):
            good = program(list_of_an_app, load_flag=0x800, bits=bits)
            self.assertEqual(self.check(good, "--flag-counts")[0], 0)
            self.assertEqual(self.check(good)[0], 1)
            # 0x1000 also looks beside the program
            for flag in (None, 0, 0x1000):
                self.assertEqual(self.check(program(list_of_an_app, load_flag=flag, bits=bits), "--flag-counts")[0], 1, flag)

    def test_a_program_that_needs_no_library_is_good(self):
        self.assertEqual(self.check(program({}))[0], 0)

    def test_a_file_that_cannot_be_read_is_not_good(self):
        whole = program({"KERNEL32.dll": ["ExitProcess"]})
        for wrong in (b"", b"\x7fELF" + bytes(80), whole[:0x60], whole[:RAW + 10], whole[:-6]):
            code, said = self.check(wrong)
            self.assertEqual(code, 1, said)
            self.assertIn("could not be read", said)
        with contextlib.redirect_stdout(io.StringIO()) as printed:
            self.assertEqual(windows_imports.main(["/no/such/file.exe"]), 1)
            self.assertEqual(windows_imports.main([]), 2)
            self.assertEqual(windows_imports.main(["--flag-count", "x.exe"]), 2)
        self.assertIn("could not be read", printed.getvalue())


if __name__ == "__main__":
    unittest.main()
