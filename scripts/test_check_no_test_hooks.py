#!/usr/bin/env python3
"""The marker of a test build is found in packed files too, and a file that cannot be opened is refused (scripts/check_no_test_hooks.py)."""
import bz2, gzip, io, lzma, pathlib, sys, tarfile, unittest, zipfile
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import check_no_test_hooks as check  # noqa: E402

MARKED = b"\x7fELF" + b"x" * 5000 + b"AZLIN-BUILD-MARKER:trial:why" + b"\0" * 9
CLEAN = b"\x7fELF" + b"x" * 5000


def tar(*files):
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w") as made:
        for name, data in files:
            entry = tarfile.TarInfo(name)
            entry.size = len(data)
            made.addfile(entry, io.BytesIO(data))
    return out.getvalue()


def zipped(*files):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as made:
        for name, data in files:
            made.writestr(name, data)
    return out.getvalue()


def ar(*files):
    return b"!<arch>\n" + b"".join(b"%-16s%-12d%-6d%-6d%-8s%-10d`\n" % (name, 0, 0, 0, b"100644", len(data)) + data + b"\n" * (len(data) % 2) for name, data in files)


class Packed(unittest.TestCase):
    def test_the_marker_is_found_in_each_kind(self):
        for pack in (gzip.compress, bz2.compress, lzma.compress, lambda data: tar(("a", b"1"), ("bin/b", data)), lambda data: zipped(("a", b"1"), ("b", data)),
                     lambda data: gzip.compress(tar(("bin/b", data))),
                     lambda data: ar((b"debian-binary/", b"2.0\n"), (b"control.tar.gz/", gzip.compress(tar(("control", b"odd")))), (b"data.tar.xz/", lzma.compress(tar(("usr/bin/b", data))))),
                     lambda data: zipped(("app.tar.gz", gzip.compress(tar(("b", data)))))):
            self.assertEqual(check.markers_of(pack(MARKED)), ["trial"])
            self.assertEqual(check.markers_of(pack(CLEAN)), [])

    def test_the_sentence_names_the_file_inside(self):
        with self.assertRaises(check.CannotLook) as refused:
            check.markers_of(gzip.compress(tar(("pages/shop.sdt", b"\x89SDT\r\n\x1a\n" + b"sealed" * 200))))
        self.assertIn("pages/shop.sdt is an .sdt", str(refused.exception))

    def test_what_cannot_be_opened_is_refused(self):
        for data in (b"7z\xbc\xaf\x27\x1c" + b"a" * 99, b"MSCF" + b"a" * 99, b"x" * 1000 + b"koly" + b"\0" * 508, b"\0" * 32769 + b"CD001" + b"\0" * 99, gzip.compress(MARKED)[:-20],
                     b"PK\x03\x04" + b"a" * 99, b"\x7fELF\2\1\1\0AI\2" + b"a" * 999, b"!<arch>\n" + b"a" * 99):
            with self.assertRaises(check.CannotLook, msg=data[:12]):
                check.markers_of(data)

    def test_zstd_is_opened_by_python_or_by_the_program_and_refused_without_both(self):
        packed = b"\x28\xb5\x2f\xfd" + b"a" * 99
        with mock.patch.dict(sys.modules, {"compression": None}), mock.patch.object(check.shutil, "which", return_value=None):
            with self.assertRaises(check.CannotLook):
                check.markers_of(packed)
        try:
            from compression import zstd
        except ImportError:
            return
        self.assertEqual(check.markers_of(zstd.compress(tar(("b", MARKED)))), ["trial"])

    def test_there_is_a_limit(self):
        nested = MARKED
        for _ in range(check.DEEPEST + 2):
            nested = gzip.compress(nested)
        with self.assertRaises(check.CannotLook):
            check.markers_of(nested)
        with mock.patch.object(check, "ROOM", 1000), self.assertRaises(check.CannotLook):
            check.markers_of(gzip.compress(CLEAN))

    def test_a_text_that_begins_like_a_packed_file_is_read_as_it_is(self):
        self.assertEqual(check.markers_of(b"BZh is how such a file begins"), [])


if __name__ == "__main__":
    unittest.main()
