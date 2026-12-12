#!/usr/bin/env python3
"""make_cross.py <out-dir> [symbol.svg]        -> <out-dir>/front-cross.svg

The band tile of the front page: the owner's symbol (a cross whose arms end in fleur-de-lis tips, a flower over its centre) in
one ink, repeated in a zipper. Prints the report (pitch, profile, density against the tile that the front page had before, bytes).

The symbol is ONE file, scripts/site_style/cross-symbol.svg: one <path> (even-odd, no transform) and a viewBox. To use another
symbol, replace that file (trace_symbol.py made the first one from the picture of the owner); nothing else changes.

The zipper is a half-drop: the copies of one row stand W apart, the next row is shifted by W/2 and lies H/2 lower. The tile is W x H px
(two copies), shown at that size (`--fl-tile-size`). It is a zipper when every copy has six neighbours at about the same distance:
the drop (H / 2) / W is that of a hexagonal arrangement (0.866; the first tile of the front page had 0.60, its four diagonal neighbours
stood much nearer than the two in the row and the pattern read as a square grid turned by 45 degrees). So the pitch is searched in a band of
drops (a mask search with the copy grown by the gaps, tilelib.zipper_pitch), and the copies of a row keep GAP_ROW px apart so that no row
reads as a line; the exact distances are measured on the polygons afterwards (measure_tiles.py prints them). The stamp is that of
make_brocade.py / make_fleur.py (env BODY_A, LIGHT_A, SHADE_A, RIM), nine copies of the cell inside the filter so that the edge is seamless.
"""
import math
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tilelib as T  # noqa: E402

GAP = float(os.environ.get("GAP", "1.5"))              # smallest distance between two copies that are not in a row, px
SIZE = 38                                              # the height of the copy in px (the old ornament is 44 px high)
GAP_ROW = 6.0                                          # smallest distance between two copies of a row, px
DROP = (0.84, 0.89)                                    # the band of (H / 2) / W that the pitch is searched in (0.866 is the regular hexagon)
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


def density(W, H):
    return 2e6 / (W * H)                          # copies per 1000 x 1000 px


def build(symbol=SYMBOL):
    """(svg, info): the tile, and its size, width, height and the polygons of one copy."""
    vb, d = T.read_symbol(symbol)
    ref = T.flatten(d, 0.5)
    polys, _ = scaled(ref, SIZE)
    W, H = T.zipper_pitch([polys], GAP_ROW, GAP, DROP)
    defs = '<path id="s" fill-rule="evenodd" d="%s"/>' % T.poly_d(polys)
    cell = '<use href="#s" x="0" y="0"/><use href="#s" x="%s" y="%s"/>' % (T.num(W / 2.0), T.num(H / 2.0))
    svg = T.tile_svg(W, H, defs, cell)
    return svg, dict(size=SIZE, W=W, H=H, polys=polys)


def report(svg, info):
    import measure_tiles
    raw, gz = T.sizes(svg)
    with open(OLD_TILE) as f:
        old = f.read()
    oraw, ogz = T.sizes(old)
    old_density = OLD_COPIES * 1e6 / (OLD_SHOWN * OLD_SHOWN)
    d = density(info["W"], info["H"])
    return "\n".join([
        measure_tiles.format_profile("front-cross", measure_tiles.profile(info["polys"], info["W"], info["H"])),
        "             x%.2f the copies of the old tile (%.0f); ink coverage %.1f%% (old %.1f%%); old ornament %.1f x %.1f px"
        % (d / old_density, old_density, 100 * T.tile_coverage(svg), 100 * T.tile_coverage(old), OLD_ORNAMENT[0], OLD_ORNAMENT[1]),
        "             bytes raw %d, gzipped %d (old tile %d, %d)" % (raw, gz, oraw, ogz)])


if __name__ == "__main__":
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    svg, info = build(sys.argv[2] if len(sys.argv) > 2 else SYMBOL)
    with open(os.path.join(out, "front-cross.svg"), "w") as f:
        f.write(svg)
    print(report(svg, info))
