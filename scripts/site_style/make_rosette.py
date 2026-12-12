#!/usr/bin/env python3
"""make_rosette.py <out-dir>

A candidate band tile: a carved round flower in one ink, a rosette of two rings of pointed petals (16 in the outer ring, 8 in
the inner one, which point into the gaps of the outer ring) round a boss with a spiral groove, in a zipper (half-drop) grid.
Every petal is a lens with a pointed tip; the petals of a ring are kept apart by a gap of at least PETAL_GAP px at every radius.
The pitch comes from the shape as in make_cross.py: the smallest whole-px tile in which the grown rosettes (GAP px) do not touch, and the
exact distance between the outlines is measured afterwards. Writes <out-dir>/rosette.svg and prints the report. The stamp is that of
the other bands (tilelib.py). It is a candidate for the band of a product.
"""
import math
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tilelib as T  # noqa: E402

GAP = float(os.environ.get("GAP", "1.5"))          # smallest distance between two rosettes, px
PETAL_GAP = 1.0                                     # smallest distance between two petals of a ring, px
R_OUT = 20.0                                        # radius of the rosette, px (its diameter is smaller than the old 46 px ornament)
OUTER = (16, 9.5, R_OUT, 2.8)                       # petals, from radius, to radius (the tip), widest half-width
INNER = (8, 4.4, 9.0, 1.9)


def petal(n, r0, r1, wmax, axis):
    """A lens-shaped petal along the angle `axis` (radians), from r0 to the tip at r1; its half-width is wmax at most and at every radius
    small enough that the neighbour (at 2 pi / n) stays PETAL_GAP away."""
    ts = np.linspace(0.0, 1.0, 25)
    r = r0 + (r1 - r0) * ts
    hw = np.minimum(wmax * np.sin(math.pi * ts ** 0.85) ** 0.9, np.maximum(math.pi * r / n - PETAL_GAP / 2, 0.0))
    hw[0] = hw[-1] = 0.0
    c, s = math.cos(axis), math.sin(axis)
    left = np.stack([r * c - hw * s, r * s + hw * c], axis=1)
    right = np.stack([r * c + hw * s, r * s - hw * c], axis=1)
    return T.ccw(np.concatenate([left, right[-2:0:-1]]))


def spiral(r_from, r_to, turns, width, n=60):
    th = np.linspace(0, 2 * math.pi * turns, n)
    r = r_from + (r_to - r_from) * th / th[-1]
    pts = np.stack([r * np.cos(th), r * np.sin(th)], axis=1)
    return T._along(pts, lambda s: width * (1 - 0.5 * s))


def parts():
    """([petal paths: (id, polygon)], [(id, angle in degrees) of the uses], boss shape) of one rosette centred at the origin."""
    n, r0, r1, w = OUTER
    p_out = petal(n, r0, r1, w, -math.pi / 2)
    m, q0, q1, v = INNER
    p_in = petal(m, q0, q1, v, -math.pi / 2)
    uses = [("po", k * 360.0 / n) for k in range(n)] + [("pi", 360.0 / n / 2 + k * 360.0 / m) for k in range(m)]
    boss = [T.disc_poly(0, 0, 3.4, 24), spiral(0.7, 2.3, 1.6, 0.7)]
    return [("po", p_out), ("pi", p_in)], uses, boss


def all_polys():
    """Every polygon of the rosette, placed (for the measurements)."""
    shapes, uses, boss = parts()
    d = dict(shapes)
    out = list(boss)
    for pid, a in uses:
        c, s = math.cos(math.radians(a)), math.sin(math.radians(a))
        out.append(d[pid] @ np.array([[c, s], [-s, c]]))
    return out


def build():
    shapes, uses, boss = parts()
    polys = all_polys()
    margin = 0.25
    while True:
        W, H = T.tightest(polys, GAP + margin)
        gap = T.lattice_gap(polys, W, H)
        if gap >= GAP - 1e-9:
            break
        margin += 0.125
    defs = ("".join('<path id="%s" d="%s"/>' % (pid, T.poly_d([p])) for pid, p in shapes)
            + '<g id="r">%s%s</g>' % ("".join('<use href="#%s" transform="rotate(%s)"/>' % (pid, T.num(a)) for pid, a in uses),
                                       '<path fill-rule="evenodd" d="%s"/>' % T.poly_d(boss)))
    cell = '<use href="#r" x="0" y="0"/><use href="#r" x="%s" y="%s"/>' % (T.num(W / 2.0), T.num(H / 2.0))
    return T.tile_svg(W, H, defs, cell), dict(W=W, H=H, gap=gap, polys=polys)


def report(svg, info):
    raw, gz = T.sizes(svg)
    x0, y0, x1, y1 = T.bbox(info["polys"])
    return ("rosette %.1f x %.1f px, tile %d x %d px, two rosettes, gap %.2f px (wanted %.2f)\n"
            "repeats per 1000 x 1000 px: %.0f; ink coverage %.1f%%\nbytes raw %d, gzipped %d"
            % (x1 - x0, y1 - y0, info["W"], info["H"], info["gap"], GAP, 2e6 / (info["W"] * info["H"]),
               100 * T.tile_coverage(svg), raw, gz))


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    svg, info = build()
    open(os.path.join(out, "rosette.svg"), "w").write(svg)
    print(report(svg, info))
