#!/usr/bin/env python3
"""make_damask.py <out-dir>

A candidate band tile: a baroque damask in one ink, in the manner of gilt-leather wall hangings and tone-on-tone brocades: a
pomegranate on the axis with a crown of leaves above and a palmette below, and from it two broad acanthus scrolls that end in fat round
bulbs with curled tips. The motif is drawn once for the right half and mirrored, and it repeats in a half-drop (the second motif is
W/2 to the right and H/2 below), so the pattern is mirrored along the vertical axis and every second row is shifted.
Drawn from a description and copied from no work. Writes <out-dir>/damask.svg and prints the report (repeats per 1000 x 1000 px,
coverage, bytes). The stamp is that of the other bands (tilelib.py). It is a candidate for the band of a product.
"""
import math
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tilelib as T  # noqa: E402

W, H = 76, 128                    # px: the tile holds two motifs, each 76 wide and 64 tall


def half():
    """The right half of the motif (x >= 0, y down, the pomegranate at the origin). A list of shapes (each a list of polygons)."""
    s = []
    P = math.pi
    # the scrolls first: the fat main scroll to the right, ending in a curl and a bulb, with an acanthus leaf on its back
    a = T.tendril(5.0, 2.0, 0.05, 34, [(0, 0.0), (0.3, 0.0), (0.6, -0.09), (1.0, -0.55)])
    s.append([T.ribbon(a, 7.6, head=0.22, tail_pow=0.5)])
    s.append([T.disc_poly(a[-1][0] + 1.2, a[-1][1] + 0.4, 3.9)])
    i = int(0.46 * (len(a) - 1))
    th = math.atan2(a[i + 1][1] - a[i][1], a[i + 1][0] - a[i][0])
    s.append([T.leaf(a[i][0], a[i][1], th - 1.15, 17, 8.2, 0.05)])
    j = int(0.72 * (len(a) - 1))
    th = math.atan2(a[j + 1][1] - a[j][1], a[j + 1][0] - a[j][0])
    s.append([T.leaf(a[j][0], a[j][1], th + 1.2, 11, 5.4, -0.05)])
    # the lower scroll curls the other way
    b = T.tendril(5.0, 6.0, 0.75, 26, [(0, 0.0), (0.5, 0.03), (1.0, 0.40)])
    s.append([T.ribbon(b, 5.6, head=0.25, tail_pow=0.6)])
    s.append([T.disc_poly(b[-1][0] - 0.8, b[-1][1] + 0.6, 3.1)])
    # the upper scroll
    c = T.tendril(3.0, -9.0, -1.2, 28, [(0, 0.0), (0.45, 0.03), (1.0, 0.50)])
    s.append([T.ribbon(c, 5.2, head=0.25, tail_pow=0.6)])
    s.append([T.disc_poly(c[-1][0] + 0.8, c[-1][1] + 0.9, 2.9)])
    d = T.tendril(3.0, 9.0, 1.2, 28, [(0, 0.0), (0.45, -0.03), (1.0, -0.50)])
    s.append([T.ribbon(d, 5.2, head=0.25, tail_pow=0.6)])
    s.append([T.disc_poly(d[-1][0] + 0.8, d[-1][1] - 0.9, 2.9)])
    # the leaves of the crown and of the palmette, turned a little to the side
    s.append([T.leaf(1.6, -8.0, -P / 2 + 0.78, 13, 5.2, 0.04)])
    s.append([T.leaf(1.6, 8.0, P / 2 - 0.78, 13, 5.2, -0.04)])
    # drops that fill the corners between the scrolls
    s.append([T.leaf(26.5, 17.0, 1.9, 9, 3.6, 0.06)])
    s.append([T.disc_poly(31.0, 4.5, 1.7)])
    return s


def motif():
    """The whole motif, centred at the origin: the pomegranate with its seed, the crown and palmette on the axis, and the half and its mirror."""
    s = []
    for shape in half():
        s.append(shape)
        s.append([T.mirror_x(p) for p in shape])
    # the pomegranate: an egg, a hole for its seeds, the crown leaf upright and the palmette leaf upright below
    egg = T.disc_poly(0, 0.5, 8.2, 36, ry=10.6)
    s.append([egg, T.disc_poly(0, 1.5, 2.9, 16)[::-1].copy()])
    s.append([T.leaf(0, -8.5, -math.pi / 2, 22.5, 7.4)])
    s.append([T.leaf(0, 8.5, math.pi / 2, 22.5, 7.4)])
    return s


def build():
    m = motif()
    defs = '<g id="m">%s</g>' % T.shapes_svg(m)
    cell = '<use href="#m" x="0" y="0"/><use href="#m" x="%s" y="%s"/>' % (T.num(W / 2.0), T.num(H / 2.0))
    return T.tile_svg(W, H, defs, cell), m


def report(svg):
    raw, gz = T.sizes(svg)
    return ("tile %d x %d px, two motifs\nrepeats per 1000 x 1000 px: %.0f; ink coverage %.1f%%\nbytes raw %d, gzipped %d"
            % (W, H, 2e6 / (W * H), 100 * T.tile_coverage(svg), raw, gz))


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    svg, _ = build()
    open(os.path.join(out, "damask.svg"), "w").write(svg)
    print(report(svg))
