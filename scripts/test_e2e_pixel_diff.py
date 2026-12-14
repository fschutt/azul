#!/usr/bin/env python3
"""Tests of scripts/e2e_pixel_diff.py with tiny PNGs that are made here: the same pixels in every filter and compression, a
metadata chunk added, one pixel changed, another size, other colour types and bit depths, files that are not decodable, two
folders. Standard library only.

    python3 scripts/test_e2e_pixel_diff.py
"""
import io
import json
import os
import pathlib
import struct
import sys
import tempfile
import unittest
import zlib

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import e2e_pixel_diff as tool  # noqa: E402

BPP = {(6, 8): 4, (2, 8): 3, (0, 8): 1, (4, 8): 2, (6, 16): 8, (2, 16): 6}


def chunk(kind, body):
    return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    return a if pa <= pb and pa <= pc else b if pb <= pc else c


def filtered(kind, row, previous, bpp):
    out = bytearray(len(row))
    for i, value in enumerate(row):
        a = row[i - bpp] if i >= bpp else 0
        b = previous[i]
        c = previous[i - bpp] if i >= bpp else 0
        predictor = (0, a, b, (a + b) >> 1, paeth(a, b, c))[kind]
        out[i] = (value - predictor) & 255
    return bytes(out)


def png(width, height, rows, ctype=6, depth=8, filters=(0,), level=6, before=b"", after=b"", palette=b"", trns=b"", interlace=0, bpp=None):
    """A PNG file of the rows (each a bytes of the packed samples). `filters` is the cycle of the filter types of the rows."""
    bpp = bpp or max(1, depth * {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype] // 8)
    previous, raw = bytes(len(rows[0])), bytearray()
    for y, row in enumerate(rows):
        kind = filters[y % len(filters)]
        raw += bytes([kind]) + filtered(kind, row, previous, bpp)
        previous = row
    body = zlib.compress(bytes(raw), level)
    header = struct.pack(">IIBBBBB", width, height, depth, ctype, 0, 0, interlace)
    out = tool.SIGNATURE + chunk(b"IHDR", header) + before
    if palette:
        out += chunk(b"PLTE", palette)
    if trns:
        out += chunk(b"tRNS", trns)
    half = len(body) // 2
    return out + chunk(b"IDAT", body[:half]) + chunk(b"IDAT", body[half:]) + after + chunk(b"IEND", b"")


def pixel(x, y):
    return bytes(((x * 37 + y * 11) & 255, (x * 5 + y * 91 + 3) & 255, (x * 53 + y * 7 + 200) & 255, 255 if (x + y) % 5 else 128))


WIDTH, HEIGHT = 9, 7
RGBA_ROWS = [b"".join(pixel(x, y) for x in range(WIDTH)) for y in range(HEIGHT)]
RGBA = b"".join(RGBA_ROWS)


def rgba_png(**more):
    return png(WIDTH, HEIGHT, RGBA_ROWS, **more)


def decoded(data):
    return tool.decode(data)


class Decoding(unittest.TestCase):
    def test_every_filter_and_every_level_gives_the_pixels_back(self):
        for filters in ((0,), (1,), (2,), (3,), (4,), (0, 1, 2, 3, 4), (4, 3, 2, 1, 0, 4, 0)):
            for level in (0, 1, 9):
                image = decoded(rgba_png(filters=filters, level=level))
                self.assertEqual((image.width, image.height, image.deep), (WIDTH, HEIGHT, False), (filters, level))
                self.assertEqual(image.data, RGBA, (filters, level))

    def test_rgb_gray_gray_alpha_and_palette_pictures_are_the_rgba_they_mean(self):
        rgb_rows = [b"".join(pixel(x, y)[:3] for x in range(WIDTH)) for y in range(HEIGHT)]
        image = decoded(png(WIDTH, HEIGHT, rgb_rows, ctype=2, filters=(4, 1)))
        self.assertEqual(image.data, b"".join(pixel(x, y)[:3] + b"\xff" for y in range(HEIGHT) for x in range(WIDTH)))
        grey_rows = [bytes(pixel(x, y)[0] for x in range(WIDTH)) for y in range(HEIGHT)]
        image = decoded(png(WIDTH, HEIGHT, grey_rows, ctype=0, filters=(2,)))
        self.assertEqual(image.data, b"".join(bytes([g, g, g, 255]) for row in grey_rows for g in row))
        ga_rows = [b"".join(bytes([pixel(x, y)[0], pixel(x, y)[3]]) for x in range(WIDTH)) for y in range(HEIGHT)]
        image = decoded(png(WIDTH, HEIGHT, ga_rows, ctype=4, filters=(3,)))
        self.assertEqual(image.data, b"".join(bytes([pixel(x, y)[0]] * 3 + [pixel(x, y)[3]]) for y in range(HEIGHT) for x in range(WIDTH)))
        colours = [bytes([10 * i, 20 * i, 30 * i]) for i in range(5)]
        indices = [[(x + y) % 5 for x in range(WIDTH)] for y in range(HEIGHT)]
        palette = b"".join(colours)
        for depth in (4, 8):
            rows = []
            for line in indices:
                if depth == 8:
                    rows.append(bytes(line))
                else:
                    padded = line + [0] * (len(line) % 2)
                    rows.append(bytes((padded[i] << 4) | padded[i + 1] for i in range(0, len(padded), 2)))
            image = decoded(png(WIDTH, HEIGHT, rows, ctype=3, depth=depth, palette=palette, trns=b"\x00\x80", filters=(1,), bpp=1))
            want = b"".join(colours[i] + bytes([[0, 128, 255, 255, 255][i]]) for line in indices for i in line)
            self.assertEqual(image.data, want, depth)
        two_bit = [bytes([(line[0] << 6 | line[1] << 4 | line[2] << 2 | line[3]) & 255, (line[4] << 6 | line[5] << 4 | line[6] << 2 | line[7]) & 255, (line[8] << 6) & 255]) for line in indices]
        image = decoded(png(WIDTH, HEIGHT, [bytes(r) for r in two_bit], ctype=3, depth=2, palette=palette[:12], filters=(0,), bpp=1))
        self.assertEqual(image.data[:4], colours[0] + b"\xff")
        self.assertEqual(image.width * image.height * 4, len(image.data))

    def test_a_sixteen_bit_picture_equals_the_eight_bit_one_with_the_samples_widened(self):
        rows16 = [b"".join(bytes(sample for value in pixel(x, y) for sample in (value, value)) for x in range(WIDTH)) for y in range(HEIGHT)]
        deep = decoded(png(WIDTH, HEIGHT, rows16, depth=16, filters=(4,)))
        self.assertTrue(deep.deep)
        self.assertEqual(deep.data, decoded(rgba_png()).widened().data)
        answer = tool.differ(deep, decoded(rgba_png()))
        self.assertEqual(answer, {"status": "equal"})
        rgb16 = [b"".join(bytes(s for v in pixel(x, y)[:3] for s in (v, v)) for x in range(WIDTH)) for y in range(HEIGHT)]
        image = decoded(png(WIDTH, HEIGHT, rgb16, ctype=2, depth=16, filters=(1, 2)))
        self.assertEqual(image.data[:8], b"".join(bytes([v, v]) for v in pixel(0, 0)[:3]) + b"\xff\xff")

    def test_a_colour_key_makes_the_pixel_clear(self):
        rgb_rows = [b"".join(pixel(x, y)[:3] for x in range(WIDTH)) for y in range(HEIGHT)]
        key = pixel(2, 3)[:3]
        image = decoded(png(WIDTH, HEIGHT, rgb_rows, ctype=2, trns=b"".join(b"\x00" + bytes([c]) for c in key)))
        offset = (3 * WIDTH + 2) * 4
        self.assertEqual(image.data[offset : offset + 4], key + b"\x00")
        self.assertEqual(image.data[offset + 4 : offset + 8], pixel(3, 3)[:3] + b"\xff")


class Comparing(unittest.TestCase):
    def pair(self, data_a, data_b):
        with tempfile.TemporaryDirectory() as folder:
            a, b = os.path.join(folder, "a.png"), os.path.join(folder, "b.png")
            pathlib.Path(a).write_bytes(data_a)
            pathlib.Path(b).write_bytes(data_b)
            return tool.compare_files(a, b)

    def test_the_same_pixels_in_another_compression_and_filter_are_equal(self):
        self.assertEqual(self.pair(rgba_png(filters=(0,), level=0), rgba_png(filters=(4, 1, 2), level=9)), {"status": "equal"})

    def test_a_metadata_chunk_added_changes_nothing(self):
        extra = chunk(b"tEXt", b"Software\x00some tool") + chunk(b"tIME", struct.pack(">HBBBBB", 2026, 12, 14, 10, 30, 0)) + chunk(b"gAMA", struct.pack(">I", 45455))
        self.assertEqual(self.pair(rgba_png(), rgba_png(before=extra, after=chunk(b"zTXt", b"k\x00\x00" + zlib.compress(b"v")))), {"status": "equal"})

    def test_a_picture_of_another_colour_type_with_the_same_colours_is_equal(self):
        opaque_rows = [b"".join(pixel(x, y)[:3] + b"\xff" for x in range(WIDTH)) for y in range(HEIGHT)]
        rgb_rows = [b"".join(pixel(x, y)[:3] for x in range(WIDTH)) for y in range(HEIGHT)]
        self.assertEqual(self.pair(png(WIDTH, HEIGHT, opaque_rows), png(WIDTH, HEIGHT, rgb_rows, ctype=2)), {"status": "equal"})

    def test_one_pixel_changed_is_one_pixel_in_its_box(self):
        rows = list(RGBA_ROWS)
        row = bytearray(rows[4])
        row[6 * 4] ^= 1
        rows[4] = bytes(row)
        answer = self.pair(rgba_png(), png(WIDTH, HEIGHT, rows, filters=(2,), level=1))
        self.assertEqual(answer, {"status": "pixels", "differing": 1, "bbox": [6, 4, 6, 4]})

    def test_two_pixels_far_apart_give_the_box_around_both(self):
        rows = [bytearray(r) for r in RGBA_ROWS]
        rows[1][2 * 4 + 3] ^= 0xFF
        rows[5][8 * 4 + 1] ^= 0x10
        answer = self.pair(rgba_png(), png(WIDTH, HEIGHT, [bytes(r) for r in rows]))
        self.assertEqual(answer, {"status": "pixels", "differing": 2, "bbox": [2, 1, 8, 5]})

    def test_a_picture_of_another_size_is_named_with_both_sizes(self):
        smaller = png(WIDTH - 1, HEIGHT, [row[: (WIDTH - 1) * 4] for row in RGBA_ROWS])
        self.assertEqual(self.pair(rgba_png(), smaller), {"status": "size", "a": [WIDTH, HEIGHT], "b": [WIDTH - 1, HEIGHT]})

    def test_the_fast_path_and_the_decoded_path_agree(self):
        same = tool.compare_files  # a picture with itself takes the fast path, a repaired copy takes the other
        with tempfile.TemporaryDirectory() as folder:
            a, b = os.path.join(folder, "a.png"), os.path.join(folder, "b.png")
            pathlib.Path(a).write_bytes(rgba_png(filters=(4,)))
            pathlib.Path(b).write_bytes(rgba_png(filters=(4,)))
            self.assertEqual(same(a, b), {"status": "equal"})
            pathlib.Path(b).write_bytes(rgba_png(filters=(1,)))
            self.assertEqual(same(a, b), {"status": "equal"})


class Unreadable(unittest.TestCase):
    def reason(self, data):
        with tempfile.TemporaryDirectory() as folder:
            a, b = os.path.join(folder, "a.png"), os.path.join(folder, "b.png")
            pathlib.Path(a).write_bytes(rgba_png())
            pathlib.Path(b).write_bytes(data)
            answer = tool.compare_files(a, b)
        self.assertEqual(answer["status"], "unreadable", answer)
        return answer["why"]

    def test_files_that_are_no_picture_are_named_not_crashed_on(self):
        self.assertIn("signature", self.reason(b"GIF89a" + b"\0" * 40))
        self.assertIn("signature", self.reason(b""))
        whole = rgba_png()
        self.assertIn("cut off", self.reason(whole[:-20]))
        self.assertIn("cut off", self.reason(whole[: len(whole) // 2]))
        damaged = bytearray(whole)
        damaged[20] ^= 0xFF
        self.assertIn("checksum", self.reason(bytes(damaged)))

    def test_the_side_that_is_wrong_is_named(self):
        self.assertTrue(self.reason(b"nothing").startswith("in B:"))

    def test_an_interlaced_picture_is_refused_with_the_reason(self):
        self.assertIn("interlaced", self.reason(rgba_png(interlace=1)))

    def test_a_stream_that_is_longer_or_shorter_than_the_size_says_is_refused(self):
        longer = png(WIDTH, HEIGHT, RGBA_ROWS + RGBA_ROWS)
        header = struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, 6, 0, 0, 0)
        spliced = tool.SIGNATURE + chunk(b"IHDR", header) + longer[longer.index(b"IDAT") - 4 :]
        self.assertIn("needs", self.reason(spliced))
        shorter = png(WIDTH, HEIGHT - 3, RGBA_ROWS[: HEIGHT - 3])
        header = struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, 6, 0, 0, 0)
        spliced = tool.SIGNATURE + chunk(b"IHDR", header) + shorter[shorter.index(b"IDAT") - 4 :]
        self.assertIn("needs", self.reason(spliced))

    def test_a_compression_bomb_makes_no_memory(self):
        bomb = zlib.compress(b"\x00" * 50_000_000, 9)
        header = struct.pack(">IIBBBBB", WIDTH, HEIGHT, 8, 6, 0, 0, 0)
        data = tool.SIGNATURE + chunk(b"IHDR", header) + chunk(b"IDAT", bomb) + chunk(b"IEND", b"")
        self.assertIn("needs", self.reason(data))

    def test_a_picture_over_the_limits_is_refused_before_it_is_decoded(self):
        for width, height in ((tool.MAX_SIDE + 1, 1), (0, 5), (9000, 9000)):
            header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
            data = tool.SIGNATURE + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(b"")) + chunk(b"IEND", b"")
            self.assertIn("limits", self.reason(data), (width, height))

    def test_a_palette_that_is_missing_or_too_short_is_refused(self):
        rows = [bytes([(x + y) % 9 for x in range(WIDTH)]) for y in range(HEIGHT)]
        self.assertIn("PLTE", self.reason(png(WIDTH, HEIGHT, rows, ctype=3, bpp=1)))
        self.assertIn("does not have", self.reason(png(WIDTH, HEIGHT, rows, ctype=3, palette=b"\x01\x02\x03" * 3, bpp=1)))

    def test_a_colour_type_with_a_depth_it_cannot_have_is_refused(self):
        header = struct.pack(">IIBBBBB", 2, 2, 4, 6, 0, 0, 0)
        data = tool.SIGNATURE + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(b"")) + chunk(b"IEND", b"")
        self.assertIn("is not a PNG", self.reason(data))


class Folders(unittest.TestCase):
    def build(self, folder, pictures):
        for name, data in pictures.items():
            path = pathlib.Path(folder, name)
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(data)

    def run_main(self, a, b, *more):
        out, err = io.StringIO(), io.StringIO()
        code = tool.main([a, b, *more], out, err)
        return code, out.getvalue(), err.getvalue()

    def test_folders_of_the_same_pictures_in_other_files_are_equal_and_exit_zero(self):
        with tempfile.TemporaryDirectory() as one, tempfile.TemporaryDirectory() as two:
            self.build(one, {"redesign/shot-000.png": rgba_png(), "redesign/captions.txt": b"a", "cmdbar/shot-000.png": rgba_png(level=1)})
            self.build(two, {"redesign/shot-000.png": rgba_png(filters=(4,), level=9), "redesign/captions.txt": b"b", "cmdbar/shot-000.png": rgba_png(before=chunk(b"tEXt", b"a\x00b"))})
            code, out, err = self.run_main(one, two)
            self.assertEqual((code, err), (0, ""), out)
            self.assertEqual(out.splitlines(), ["scene cmdbar: 1 equal", "scene redesign: 1 equal", "total: 2 equal"])

    def test_a_difference_a_missing_picture_and_an_unreadable_one_are_reported_and_exit_one(self):
        rows = [bytearray(r) for r in RGBA_ROWS]
        rows[0][0] ^= 1
        with tempfile.TemporaryDirectory() as one, tempfile.TemporaryDirectory() as two:
            self.build(one, {"s/shot-000.png": rgba_png(), "s/shot-001.png": rgba_png(), "s/shot-002.png": rgba_png(), "t/shot-000.png": rgba_png()})
            self.build(two, {"s/shot-000.png": png(WIDTH, HEIGHT, [bytes(r) for r in rows]), "s/shot-001.png": b"not a picture", "t/shot-000.png": rgba_png(), "t/shot-001.png": rgba_png()})
            code, out, err = self.run_main(one, two)
            self.assertEqual((code, err), (1, ""), out)
            lines = out.splitlines()
            self.assertIn("s/shot-000.png: pixels 1 differ, in the box x 0..0, y 0..0", lines)
            self.assertIn("s/shot-001.png: unreadable: in B: the file does not begin with the signature of a PNG", lines)
            self.assertIn("s/shot-002.png: only in A", lines)
            self.assertIn("t/shot-001.png: only in B", lines)
            self.assertIn("scene s: 1 pixels, 1 unreadable, 1 only in A", lines)
            self.assertIn("scene t: 1 equal, 1 only in B", lines)
            self.assertEqual(lines[-1], "total: 1 equal, 1 pixels, 1 unreadable, 1 only in A, 1 only in B")

    def test_the_json_answer_has_the_counts_and_no_pixel_values(self):
        rows = [bytearray(r) for r in RGBA_ROWS]
        rows[2][4] ^= 7
        with tempfile.TemporaryDirectory() as one, tempfile.TemporaryDirectory() as two:
            self.build(one, {"s/shot-000.png": rgba_png()})
            self.build(two, {"s/shot-000.png": png(WIDTH, HEIGHT, [bytes(r) for r in rows])})
            code, out, _ = self.run_main(one, two, "--json")
        self.assertEqual(code, 1)
        answer = json.loads(out)
        self.assertEqual(answer["pictures"]["s/shot-000.png"], {"bbox": [1, 2, 1, 2], "differing": 1, "status": "pixels"})
        self.assertEqual(answer["total"], {"pixels": 1})

    def test_a_folder_that_is_not_one_and_folders_without_pictures_exit_two(self):
        with tempfile.TemporaryDirectory() as one:
            code, _, err = self.run_main(one, os.path.join(one, "nothing-here"))
            self.assertEqual(code, 2)
            self.assertIn("is not a folder", err)
            code, _, err = self.run_main(one, one)
            self.assertEqual(code, 2)
            self.assertIn("neither folder holds a PNG", err)


if __name__ == "__main__":
    unittest.main()
