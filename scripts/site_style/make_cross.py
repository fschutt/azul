#!/usr/bin/env python3
"""make_cross.py <out-dir> [symbol.svg]

The band tile of the front page: the owner's symbol (a cross whose arms end in fleur-de-lis tips, a flower over its centre) in
one ink, repeated in a zipper. Writes <out-dir>/front-cross.svg and prints the report (pitch, gap, density against the tile
that the front page had before, bytes).

The symbol is ONE file, scripts/site_style/cross-symbol.svg: one <path> (even-odd, no transform) and a viewBox. To use another
symbol, replace that file (trace_symbol.py made the first one from the picture of the owner); nothing else changes.

The zipper is a half-drop: the copies of one row stand W apart, the next row is shifted by W/2 and lies H/2 lower, so that the arms of
one copy sit between the arms of its diagonal neighbours. The tile is W x H px (two copies), shown at that size (`--fl-tile-size`).
How tight the pitch is comes from the shape, not from the eye: the copy is drawn as a mask (8 samples per px), grown by the
minimum gap GAP (1.5 px), and W and H are the smallest whole px for which no grown copy touches another copy of the lattice;
the exact distance between the outlines is then measured on the polygons and has to be at least GAP. The size of the copy
is chosen the same way: the largest copy that is not bigger than the ornament of the old tile (the horns medallion, 46 x 44 px) and still
makes the pattern FACTOR (2.0) times as dense in copies as the old tile did. The stamp is that of make_brocade.py / make_fleur.py (env
BODY_A, LIGHT_A, SHADE_A, RIM), nine copies of the cell inside the filter so that the edge is seamless. SIZE=<px> forces a size.
"""
import math
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tilelib as T  # noqa: E402

GAP = float(os.environ.get("GAP", "1.5"))              # smallest distance between two copies, px
FACTOR = float(os.environ.get("FACTOR", "2.0"))        # wanted density against the old tile
OLD_TILE = os.path.join(T.HERE, "..", "..", "doc", "templates", "patterns", "horns.svg")
OLD_SHOWN = 72.0                                       # px the old tile is shown at (its viewBox is 88 units)
OLD_COPIES = 2                                         # medallions in one old tile
OLD_ORNAMENT = (46.2, 44.2)                            # px, the horns medallion: 2 x the extent of its quadrant x 72 / 88
SYMBOL = os.path.join(T.HERE, "cross-symbol.svg")


def scaled(polys, size):
    x0, y0, x1, y1 = T.bbox(polys)
    k = size / max(x1 - x0, y1 - y0)
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    return [(p - np.array([cx, cy])) * k for p in polys], k


def pitch_for(polys_ref, size):
    """The copy at `size` px, the tightest tile and the exact gap; the tile grows by a pixel until the exact gap is at least GAP."""
    polys, _ = scaled(polys_ref, size)
    margin = 0.25                                 # the raster has 1/8 px steps: grow the copy a little more until the exact gap holds
    while True:
        W, H = T.tightest(polys, GAP + margin)
        gap = T.lattice_gap(polys, W, H)
        if gap >= GAP - 1e-9:
            return polys, W, H, gap
        margin += 0.125


def density(W, H):
    return 2e6 / (W * H)                          # copies per 1000 x 1000 px


def choose_size(polys_ref):
    """The largest copy (whole px) that is not larger than the old ornament and makes the pattern FACTOR times as dense."""
    old = OLD_COPIES * 1e6 / (OLD_SHOWN * OLD_SHOWN)
    limit = int(min(OLD_ORNAMENT))
    for size in range(limit, 10, -1):
        polys, W, H, gap = pitch_for(polys_ref, size)
        if density(W, H) >= FACTOR * old:
            return size
    raise SystemExit("no size gives %.1f times the old density" % FACTOR)


def build(symbol=SYMBOL, size=None):
    vb, d = T.read_symbol(symbol)
    ref = T.flatten(d, 0.5)
    if size is None:
        size = float(os.environ["SIZE"]) if "SIZE" in os.environ else choose_size(ref)
    polys, W, H, gap = pitch_for(ref, size)
    path = T.poly_d(polys)
    defs = '<path id="s" fill-rule="evenodd" d="%s"/>' % path
    cell = '<use href="#s" x="0" y="0"/><use href="#s" x="%s" y="%s"/>' % (T.num(W / 2.0), T.num(H / 2.0))
    svg = T.tile_svg(W, H, defs, cell)
    return svg, dict(size=size, W=W, H=H, gap=gap, polys=polys)


def report(svg, info):
    raw, gz = T.sizes(svg)
    with open(OLD_TILE) as f:
        old = f.read()
    oraw, ogz = T.sizes(old)
    old_density = OLD_COPIES * 1e6 / (OLD_SHOWN * OLD_SHOWN)
    x0, y0, x1, y1 = T.bbox(info["polys"])
    lines = [
        "copy %.1f x %.1f px (old ornament %.1f x %.1f), tile %d x %d px, two copies, gap %.2f px (wanted %.2f)"
        % (x1 - x0, y1 - y0, OLD_ORNAMENT[0], OLD_ORNAMENT[1], info["W"], info["H"], info["gap"], GAP),
        "copies per 1000 x 1000 px: %.0f (old %.0f, x%.2f); ink coverage %.1f%% (old %.1f%%)"
        % (density(info["W"], info["H"]), old_density, density(info["W"], info["H"]) / old_density,
           100 * T.tile_coverage(svg), 100 * T.tile_coverage(old)),
        "bytes raw %d, gzipped %d (old tile %d, %d)" % (raw, gz, oraw, ogz),
    ]
    return "\n".join(lines)


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    svg, info = build(sys.argv[2] if len(sys.argv) > 2 else SYMBOL)
    open(os.path.join(out, "front-cross.svg"), "w").write(svg)
    print(report(svg, info))
