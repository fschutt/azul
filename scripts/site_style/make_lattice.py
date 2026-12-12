#!/usr/bin/env python3
"""make_lattice.py <out-dir>

A candidate band tile: a lattice of six-pointed stars in one ink, as in the carved screens of a window. The stars stand in a half-drop
(a hexagonal arrangement: every second row is shifted by half a pitch) and touch tip to tip. Each star is an outline of LINE px, with
a hexagon and a small six-petal rosette in its middle; in the three-cornered gaps between the stars sits a small three-leaf
rosette. Writes <out-dir>/lattice.svg and prints the report. The stamp is that of the other bands (tilelib.py). It is a candidate for
the band of a product.
"""
import math
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tilelib as T  # noqa: E402

W = 36                                    # px between two stars of a row (the tip of a star is at W / 2)
H = 62                                    # two rows: 2 * W * sqrt(3) / 2 = 62.35, rounded to whole px (the lattice is 0.6% flatter)
LINE = 1.3                                # px, the width of the lines
RO = W / 2.0
RI = RO / math.sqrt(3)


def star():
    """The six-pointed star: tips at 0, 60, 120 ... degrees (towards the neighbours), the corners between them at RI."""
    return np.array([((RO if k % 2 == 0 else RI) * math.cos(math.radians(30 * k)),
                      (RO if k % 2 == 0 else RI) * math.sin(math.radians(30 * k))) for k in range(12)])


def hexagon(r):
    return np.array([(r * math.cos(math.radians(60 * k + 30)), r * math.sin(math.radians(60 * k + 30))) for k in range(6)])


def motifs():
    """(star shapes, gap shapes): each a list of shapes, a shape being a list of polygons (even-odd)."""
    shapes = [T.ring(star(), LINE), T.ring(hexagon(RI * 0.92), LINE * 0.85)]
    for k in range(6):
        a = math.radians(30 + 60 * k)
        shapes.append([T.leaf(1.1 * math.cos(a), 1.1 * math.sin(a), a, 6.4, 3.0)])
    shapes.append([T.disc_poly(0, 0, 1.3, 14)])
    gap = []
    for k in range(3):
        a = math.radians(90 + 120 * k)
        gap.append([T.leaf(0.8 * math.cos(a), 0.8 * math.sin(a), a, 6.0, 2.6)])
    gap.append([T.disc_poly(0, 0, 1.2, 14)])
    return shapes, gap


def copy_polys():
    """Every polygon of one star with its rosette (for measure_tiles.py)."""
    return [p for shape in motifs()[0] for p in shape]


def build():
    s, g = motifs()
    down = [[T.ccw(p * np.array([1.0, -1.0])) for p in shape] for shape in g]    # the other kind of triangle points the other way
    defs = '<g id="s">%s</g><g id="u">%s</g><g id="d">%s</g>' % (T.shapes_svg(s), T.shapes_svg(g), T.shapes_svg(down))
    # the gap rosettes sit at the centroids of the two kinds of triangle, from both stars of the cell
    uses = ""
    for (px, py) in ((0.0, 0.0), (W / 2.0, H / 2.0)):
        uses += '<use href="#s" x="%s" y="%s"/>' % (T.num(px), T.num(py))
        uses += '<use href="#u" x="%s" y="%s"/>' % (T.num(px + W / 2.0), T.num(py + H / 6.0))
        uses += '<use href="#d" x="%s" y="%s"/>' % (T.num(px), T.num(py + H / 3.0))
    return T.tile_svg(W, H, defs, uses)


def report(svg):
    raw, gz = T.sizes(svg)
    return ("tile %d x %d px, two stars (and four gap rosettes)\nrepeats per 1000 x 1000 px: %.0f; ink coverage %.1f%%\nbytes raw %d, gzipped %d"
            % (W, H, 2e6 / (W * H), 100 * T.tile_coverage(svg), raw, gz))


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    svg = build()
    open(os.path.join(out, "lattice.svg"), "w").write(svg)
    print(report(svg))
