#!/usr/bin/env python3
"""Tests of the band tile generators (make_cross.py, make_damask.py, make_rosette.py, make_lattice.py) and of the tiles in
doc/templates/patterns that they wrote. Needs numpy. No cargo.

    python3 scripts/site_style/test_tiles.py

What is asserted, from the geometry of the files:
  * a tile is valid SVG, has the stamp filter and nine copies of its cell, and is as large as its viewBox says;
  * a tile is seamless: the ink of the nine cells it draws equals the ink of forty-nine cells (nothing beyond the nine reaches
    into the tile), and the nine tiles of a 3 x 3 window are equal, so the left edge continues the right edge and the top the bottom;
  * the cross keeps the gap between its copies (the exact distance between the outlines, and the raster of two copies does not touch);
  * the cross is at least 1.5 times as dense as the tile the front page had, and no copy is larger than the ornament of that tile;
  * every tile is below the byte budget (60,000 bytes raw);
  * the committed tile is what the generator writes.
"""
import gzip
import os
import re
import sys
import unittest

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import make_cross  # noqa: E402
import make_damask  # noqa: E402
import make_lattice  # noqa: E402
import make_rosette  # noqa: E402
import tilelib as T  # noqa: E402

PATTERNS = os.path.join(HERE, "..", "..", "doc", "templates", "patterns")
COMMITTED = {"front-cross.svg": None, "damask.svg": make_damask.build, "rosette.svg": make_rosette.build,
             "lattice.svg": make_lattice.build}


def committed(name):
    with open(os.path.join(PATTERNS, name)) as f:
        return f.read()


def same(a, b):
    """Two masks are the same up to the samples that lie exactly on an edge (a tie of the raster, at most 0.1% of the samples)."""
    return a.shape == b.shape and int((a != b).sum()) <= max(4, a.size // 1000)


class Symbol(unittest.TestCase):
    def test_the_symbol_is_one_path_and_mirrored(self):
        vb, d = T.read_symbol(make_cross.SYMBOL)
        with open(make_cross.SYMBOL) as f:
            self.assertIn("evenodd", f.read())
        polys = T.flatten(d, 0.5)
        self.assertGreaterEqual(len(polys), 5, "the outline and the cuts")
        x0, y0, x1, y1 = T.bbox(polys)
        self.assertLess(abs(x0 + x1), 2.0, "centred left to right")
        self.assertLess(abs(y0 + y1), 2.0, "centred top to bottom")
        big = T.rasterise(polys, (-120, -125, 120, 125), 1)
        self.assertLess(float((big != big[:, ::-1]).mean()), 0.01, "mirrored left to right")

    def test_a_symbol_of_the_owner_can_be_swapped_in_with_curves(self):
        d = "M0,-10 C6,-10 10,-6 10,0 S6,10 0,10 Q-10,10 -10,0 A10,10 0 0 1 0,-10 Z"
        polys = T.flatten(d, 0.5)
        self.assertEqual(len(polys), 1)
        self.assertAlmostEqual(T.area_evenodd(polys, 8), 314.0, delta=25.0)


class Tiles(unittest.TestCase):
    def check_tile(self, svg, W, H):
        self.assertTrue(svg.startswith("<svg ") and svg.rstrip().endswith("</svg>"))
        self.assertIn('viewBox="0 0 %d %d"' % (W, H), svg)
        self.assertIn('width="%d" height="%d"' % (W, H), svg)
        self.assertEqual(len(re.findall(r'<use href="#cell" x="-?\d+" y="-?\d+"/>', svg)), 9)
        self.assertEqual({(int(x), int(y)) for x, y in re.findall(r'<use href="#cell" x="(-?\d+)" y="(-?\d+)"/>', svg)},
                         {(i * W, j * H) for i in (-1, 0, 1) for j in (-1, 0, 1)})
        self.assertIn('<filter id="st" filterUnits="userSpaceOnUse" x="%d" y="%d" width="%d" height="%d"' % (-W, -H, 3 * W, 3 * H), svg)
        self.assertIn(T.INK, svg)
        self.assertLessEqual(len(svg.encode()), T.MAX_TILE_BYTES, "the Pages artifact is near its limit")
        import xml.etree.ElementTree as ET
        ET.fromstring(svg)

    def check_seamless(self, svg):
        (W, H), _ = T.tile_shapes(svg)
        W, H = int(W), int(H)
        res = 2
        nine = T.tile_mask(svg, res)
        many = T.tile_mask(svg, res, cells=range(-3, 4))
        self.assertTrue(same(nine, many), "something beyond the nine cells reaches into the tile")
        win = T.tile_mask(svg, res, cells=range(-4, 5), window=(-W, -H, 2 * W, 2 * H))
        bw, bh = W * res, H * res
        mid = win[bh:2 * bh, bw:2 * bw]
        self.assertTrue(same(mid, nine))
        for i in range(3):
            for j in range(3):
                self.assertTrue(same(win[j * bh:(j + 1) * bh, i * bw:(i + 1) * bw], mid), "block %d,%d differs" % (i, j))

    def test_the_committed_tiles_are_valid_seamless_and_within_the_budget(self):
        for name in COMMITTED:
            svg = committed(name)
            (W, H), shapes = T.tile_shapes(svg)
            with self.subTest(tile=name):
                self.check_tile(svg, int(W), int(H))
                self.check_seamless(svg)
                self.assertGreater(len(shapes), 0)
                cov = T.tile_coverage(svg)
                self.assertTrue(0.10 < cov < 0.60, "coverage %.2f" % cov)

    def test_the_committed_tile_is_what_the_generator_writes(self):
        svg, _ = make_cross.build()
        self.assertEqual(svg, committed("front-cross.svg"))
        self.assertEqual(make_damask.build()[0], committed("damask.svg"))
        self.assertEqual(make_rosette.build()[0], committed("rosette.svg"))
        self.assertEqual(make_lattice.build(), committed("lattice.svg"))

    def test_the_byte_budget_is_small(self):
        total = 0
        for name in COMMITTED:
            raw = len(committed(name).encode())
            gz = len(gzip.compress(committed(name).encode(), 9, mtime=0))
            total += raw
            self.assertLess(raw, 30000, name)
            self.assertLess(gz, raw)
        self.assertLess(total, 60000, "the four tiles together")


class Cross(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.svg, cls.info = make_cross.build()

    def test_the_copies_keep_the_gap_exactly_and_by_raster(self):
        polys, W, H = self.info["polys"], self.info["W"], self.info["H"]
        self.assertGreaterEqual(T.lattice_gap(polys, W, H), make_cross.GAP - 1e-9)
        self.assertLess(self.info["gap"], make_cross.GAP + 1.0, "tight: the gap is the wanted one and the whole px of the tile")
        # the raster: no copy touches another one, not even with the gap added (a quarter px less than the exact measure)
        res = 8
        x0, y0, x1, y1 = T.bbox(polys)
        pad = make_cross.GAP + 1
        A = T.rasterise(polys, (x0 - pad, y0 - pad, x1 + pad, y1 + pad), res)
        D = T.grown(A, (make_cross.GAP - 0.25) * res)
        for vx, vy in T.lattice_vectors(W, H, (x1 - x0 + pad, y1 - y0 + pad)):
            self.assertFalse(T.collides(D, A, int(round(vx * res)), int(round(vy * res))), (vx, vy))
        # and the lattice is a half-drop: the second copy is W/2 to the right and H/2 below
        self.assertIn('<use href="#s" x="%s" y="%s"/>' % (T.num(W / 2.0), T.num(H / 2.0)), self.svg)

    def test_the_tile_is_denser_than_the_old_one_and_no_copy_is_larger(self):
        W, H = self.info["W"], self.info["H"]
        old = make_cross.OLD_COPIES * 1e6 / (make_cross.OLD_SHOWN ** 2)
        self.assertGreaterEqual((2e6 / (W * H)) / old, 1.5)
        x0, y0, x1, y1 = T.bbox(self.info["polys"])
        self.assertLessEqual(x1 - x0, make_cross.OLD_ORNAMENT[0] + 1e-6)
        self.assertLessEqual(y1 - y0, make_cross.OLD_ORNAMENT[1] + 1e-6)
        # the old figures are those of the file: 88 units shown at 72 px, two medallions
        with open(make_cross.OLD_TILE) as f:
            horns = f.read()
        self.assertIn('viewBox="0 0 88 88"', horns)
        qx = [float(v) for v in re.findall(r"[ML](-?[0-9.]+),", re.search(r'<g id="q_horns">(.*?)</g>', horns, re.S).group(1))]
        self.assertAlmostEqual(2 * max(qx) * 72 / 88, make_cross.OLD_ORNAMENT[0], delta=2.5)

    def test_the_gap_and_size_come_from_the_shape_not_from_the_eye(self):
        # a different symbol gives a different pitch: a plain square of 40 px (no stamp, nothing else) needs 41.5 px of room
        square = [np.array([[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]])]
        W, H = T.tightest(square, 1.5 + 0.25)
        self.assertGreaterEqual(W, 42)
        self.assertGreaterEqual(H, 2 * 41)


class Candidates(unittest.TestCase):
    def test_each_generator_writes_a_valid_seamless_tile(self):
        for name, build in (("damask", make_damask.build), ("rosette", make_rosette.build)):
            svg = build()[0]
            (W, H), _ = T.tile_shapes(svg)
            with self.subTest(tile=name):
                Tiles().check_tile(svg, int(W), int(H))
        svg = make_lattice.build()
        Tiles().check_tile(svg, make_lattice.W, make_lattice.H)

    def test_the_rosette_keeps_its_petals_apart(self):
        shapes, uses, boss = make_rosette.parts()
        d = dict(shapes)
        n = make_rosette.OUTER[0]
        a = d["po"]
        c, s = np.cos(2 * np.pi / n), np.sin(2 * np.pi / n)
        b = a @ np.array([[c, s], [-s, c]])
        self.assertGreaterEqual(T.min_distance([a], [b]), make_rosette.PETAL_GAP - 0.05)

    def test_the_lattice_is_a_hexagonal_half_drop(self):
        self.assertAlmostEqual(make_lattice.H / (2 * make_lattice.W * np.sqrt(3) / 2), 1.0, delta=0.01)
        svg = make_lattice.build()
        self.assertEqual(svg.count('<use href="#s"'), 2)


if __name__ == "__main__":
    unittest.main()
