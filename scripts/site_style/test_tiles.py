#!/usr/bin/env python3
"""Tests of the band tile generators (make_cross.py, make_damask.py, make_rosette.py, make_lattice.py) and of the tiles in
doc/templates/patterns that they wrote. Needs numpy. No cargo.

    python3 scripts/site_style/test_tiles.py

What is asserted, from the geometry of the files:
  * a tile is valid SVG, has the stamp filter and nine copies of its cell, and is as large as its viewBox says;
  * a tile is seamless: the ink of the nine cells it draws equals the ink of forty-nine cells (nothing beyond the nine reaches
    into the tile), and the nine tiles of a 3 x 3 window are equal, so the left edge continues the right edge and the top the bottom;
  * the cross and the damask are a zipper like the rosette and the lattice: six neighbours at about the same distance (within 10
    percent), the diagonal ones are the offset line (a drop of a hexagon), and no copy touches the copy next to it in its row, so no row
    reads as a line (measure_tiles.py; the old cross had a drop of 0.60 and the old damask touched in the row); the sizes and the
    numbers are those that the owner picked from the candidate sheet (cross 42 x 71, damask 72 x 119);
  * the cross and the damask keep their gaps (the exact distances between the outlines, and the raster of two copies does not touch);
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
import measure_tiles as M  # noqa: E402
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

    def check_gaps(self, polys, W, H, gap_row, gap):
        """The exact distances hold, and the raster of two copies does not touch (the grown copy, a quarter px less than the gap)."""
        row, other = T.lattice_gaps(polys, W, H)
        self.assertGreaterEqual(row, gap_row - 1e-9)
        self.assertGreaterEqual(other, gap - 1e-9)
        res = 8
        x0, y0, x1, y1 = T.bbox(polys)
        pad = max(gap_row, gap) + 1
        A = T.rasterise(polys, (x0 - pad, y0 - pad, x1 + pad, y1 + pad), res)
        Dr, Do = T.grown(A, (gap_row - 0.25) * res), T.grown(A, (gap - 0.25) * res)
        for vx, vy in T.lattice_vectors(W, H, (x1 - x0 + pad, y1 - y0 + pad)):
            D = Dr if (vy == 0 and abs(vx) == W) else Do
            self.assertFalse(T.collides(D, A, int(round(vx * res)), int(round(vy * res))), (vx, vy))

    def test_the_cross_is_a_zipper_and_keeps_its_gaps_exactly_and_by_raster(self):
        W, H = self.info["W"], self.info["H"]
        self.assertEqual((W, H), (42, 71))
        p = M.profile(self.info["polys"], W, H)
        self.assertTrue(M.is_zipper(p), M.format_profile("front-cross", p))
        self.assertTrue(make_cross.DROP[0] <= p["drop"] <= make_cross.DROP[1], p["drop"])
        self.check_gaps(self.info["polys"], W, H, make_cross.GAP_ROW, make_cross.GAP)
        self.assertGreaterEqual(p["gap_row"], make_cross.GAP_ROW - 1e-9)
        # the lattice is a half-drop: the second copy is W/2 to the right and H/2 below
        self.assertIn('<use href="#s" x="%s" y="%s"/>' % (T.num(W / 2.0), T.num(H / 2.0)), self.svg)

    def test_the_old_cross_would_fail_the_measure_and_the_new_tile_is_not_the_old_one(self):
        # the tile of before: 44 x 53 px, drop 0.60, the four diagonal neighbours nearer than the two in the row
        old = M.profile([np.array([[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]])], 44, 53)
        self.assertFalse(M.is_zipper(old))
        self.assertAlmostEqual(old["spread"], 0.783, places=3)
        self.assertGreaterEqual(M.profile(self.info["polys"], self.info["W"], self.info["H"])["drop"], 0.8)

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

    def test_the_gaps_and_the_pitch_come_from_the_shape_not_from_the_eye(self):
        # a plain square of 40 px (no stamp, nothing else) in a band of drops: the row gap and the gap to the others are kept exactly
        square = [np.array([[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]])]
        W, H = T.zipper_pitch([square], 6.0, 1.5, (0.84, 0.89))
        self.assertGreaterEqual(W, 46)
        self.assertTrue(0.84 <= (H / 2.0) / W <= 0.89)
        row, other = T.lattice_gaps(square, W, H)
        self.assertGreaterEqual(row, 6.0 - 1e-9)
        self.assertGreaterEqual(other, 1.5 - 1e-9)


class Measure(unittest.TestCase):
    """measure_tiles.py: the numbers that say whether a tile reads as a zipper or as a grid."""

    @classmethod
    def setUpClass(cls):
        cls.profiles = M.committed_profiles()

    def test_the_rosette_and_the_lattice_are_the_reference_profile(self):
        for name in ("rosette", "lattice"):
            p = self.profiles[name]
            with self.subTest(tile=name):
                self.assertTrue(M.is_zipper(p), M.format_profile(name, p))
                self.assertTrue(0.75 <= p["drop"] <= 0.98, p["drop"])
                self.assertTrue(55.0 <= p["angle"] <= 62.0, p["angle"])

    def test_the_cross_and_the_damask_have_the_profile_of_the_reference_and_the_numbers_of_the_pick(self):
        # (tile size, drop, smallest gap in the row, smallest gap to the diagonal neighbours) as measured for the two that the owner picked
        picked = {"front-cross": ((42, 71), 0.845, 6.2, 11.9), "damask": ((72, 119), 0.826, 6.6, 9.9)}
        for name, (size, drop, row, diag) in picked.items():
            p = self.profiles[name]
            with self.subTest(tile=name):
                self.assertEqual((p["W"], p["H"]), size)
                self.assertTrue(M.is_zipper(p), M.format_profile(name, p))
                # the six neighbours within 10 percent of the distance of the row: the diagonal ones are the offset line
                self.assertTrue(0.9 <= p["diag"] / p["row"] <= 1.1)
                self.assertAlmostEqual(p["drop"], drop, delta=0.005)
                # no copy touches its neighbour in the row, so no row reads as a line, and no two copies touch
                self.assertAlmostEqual(p["gap_row"], row, delta=0.1)
                self.assertAlmostEqual(p["gap_diag"], diag, delta=0.1)
                self.assertGreaterEqual(p["gap_row"], 6.0 - 1e-9)
                self.assertLess(p["size"][0], p["W"])

    def test_the_numbers_are_those_of_the_geometry(self):
        # a square of 40 px, 50 wide and 100 high for two rows (a drop of 1): gaps of 10 to the row neighbour and to the diagonal ones
        sq = [np.array([[-20.0, -20.0], [20.0, -20.0], [20.0, 20.0], [-20.0, 20.0]])]
        p = M.profile(sq, 50, 100)
        self.assertAlmostEqual(p["gap_row"], 10.0)
        self.assertAlmostEqual(p["gap_diag"], 10.0)
        self.assertAlmostEqual(p["gap_vert"], 60.0)
        self.assertAlmostEqual(p["drop"], 1.0)
        self.assertAlmostEqual(p["diag"], np.hypot(25, 50))
        self.assertAlmostEqual(p["copies_per_mpx"], 400.0)
        # a regular hexagon of copies: a drop of 0.866 and a spread of 1
        q = M.profile(sq, 60, 104)
        self.assertAlmostEqual(q["spread"], 1.0, delta=0.005)

    def test_copies_that_touch_in_the_row_while_the_others_keep_away_read_as_lines(self):
        wide = [np.array([[-40.0, -10.0], [40.0, -10.0], [40.0, 10.0], [-40.0, 10.0]])]
        p = M.profile(wide, 80, 135)
        self.assertEqual(p["gap_row"], 0.0)
        self.assertTrue(M.row_is_a_line(p))
        self.assertFalse(M.is_zipper(p))
        # in the lattice all six touch, and that reads as a lattice
        self.assertFalse(M.row_is_a_line(self.profiles["lattice"]))

    def test_the_numbers_of_a_tile_file_are_those_of_its_generator(self):
        for name, build in (("front-cross.svg", make_cross.build), ("damask.svg", make_damask.build), ("rosette.svg", make_rosette.build)):
            with self.subTest(tile=name):
                f = M.file_profile(committed(name))
                svg, info = build()
                g = M.profile(info["polys"], info["W"], info["H"])
                for key in ("W", "H", "drop", "spread", "row", "diag"):
                    self.assertAlmostEqual(f[key], g[key], places=6)
                self.assertAlmostEqual(f["gap_row"], g["gap_row"], delta=0.05)
                self.assertAlmostEqual(f["gap_diag"], g["gap_diag"], delta=0.05)

    def test_the_damask_keeps_its_gaps_and_the_motif_is_narrower_than_the_pitch(self):
        svg, info = make_damask.build()
        W, H = info["W"], info["H"]
        self.assertEqual((W, H), (72, 119))
        p = M.profile(info["polys"], W, H)
        self.assertTrue(make_damask.DROP[0] <= p["drop"] <= make_damask.DROP[1], p["drop"])
        self.assertLess(p["size"][0], W)
        row, other = T.lattice_gaps(info["polys"], W, H)
        self.assertGreaterEqual(row, make_damask.GAP_ROW - 1e-9)
        self.assertGreaterEqual(other, make_damask.GAP - 1e-9)
        Tiles().check_tile(svg, W, H)


class Generators(unittest.TestCase):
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
