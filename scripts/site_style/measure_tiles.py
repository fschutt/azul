#!/usr/bin/env python3
"""measure_tiles.py [tile ...]             the tiles the generators write (front-cross damask rosette lattice; all by default)
   measure_tiles.py --file <tile.svg> ...   a finished tile of two equal copies (any file)

Measures how a half-drop tile reads, from the geometry of one copy (no picture). A zipper is a hexagonal arrangement: every copy has
six neighbours at about the same distance (two in its row, four on the two rows next to it, which are shifted by half a pitch), and
the neighbours of the next rows are clearly the offset line. When the rows are shifted by less than a hexagon needs, the four diagonal
neighbours come much nearer than the two in the row and the pattern reads as a square grid turned by 45 degrees. When the copies of a row
touch, the row reads as a line.

For the lattice a = (W, 0), b = (W/2, H/2) the profile of a tile is:
  drop      (H / 2) / W: 0.866 is a regular hexagon, below 0.75 the diagonal neighbours are too near
  angle     of the diagonal neighbour, from the row: 60 degrees for the hexagon
  row       distance of the two neighbours in the row (W), diag the distance of the four on the next rows, vert the one straight above (H)
  spread    diag / row: 1.0 for the hexagon; a tile is a zipper when it is within 0.9 .. 1.1 and its rows are not lines
  gaps      the smallest distance between the outline of a copy and the outline of its horizontal, its diagonal and its vertical neighbour

The rosette and the lattice are the reference profile (the owner takes them for the zipper he wants). Prints one block per tile.
"""
import math
import os
import sys

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tilelib as T  # noqa: E402


def profile(polys, W, H):
    """The numbers of a tile from the polygons of one copy centred on its lattice point."""
    diag = math.hypot(W / 2.0, H / 2.0)

    def gap(vx, vy):
        return T.min_distance(polys, [p + np.array([vx, vy]) for p in polys])
    x0, y0, x1, y1 = T.bbox(polys)
    return dict(
        W=W, H=H, drop=(H / 2.0) / W, angle=math.degrees(math.atan2(H / 2.0, W / 2.0)), row=float(W), diag=diag, vert=float(H),
        spread=diag / W, size=(x1 - x0, y1 - y0),
        gap_row=gap(W, 0), gap_diag=min(gap(W / 2.0, H / 2.0), gap(-W / 2.0, H / 2.0)), gap_vert=gap(0, H),
        copies_per_mpx=2e6 / (W * H))


def row_is_a_line(p):
    """The copies of a row touch while the copies of the next rows keep away: the row reads as a line (a stripe, so a grid)."""
    return p["gap_row"] < 1.0 and p["gap_diag"] > 3.0


def is_zipper(p):
    """A hexagonal half-drop: six neighbours within 10 percent of each other, and no row that reads as a line."""
    return 0.9 <= p["spread"] <= 1.1 and not row_is_a_line(p)


def verdict(p):
    if is_zipper(p):
        return "(zipper)"
    return "(rows read as lines)" if row_is_a_line(p) else "(NOT a zipper)"


def format_profile(name, p):
    return ("%-12s tile %3d x %3d  copy %.1f x %.1f px  %.0f copies per 1000 x 1000 px\n"
            "             drop %.3f  angle %.1f deg  row %.1f  diag %.1f  vert %.1f  spread %.3f %s\n"
            "             gap row %.1f  diag %.1f  vert %.1f px"
            % (name, p["W"], p["H"], p["size"][0], p["size"][1], p["copies_per_mpx"], p["drop"], p["angle"], p["row"], p["diag"],
               p["vert"], p["spread"], verdict(p), p["gap_row"], p["gap_diag"], p["gap_vert"]))


def file_profile(svg):
    """The profile of a finished tile of two equal copies in a half-drop (the cell of front-cross, damask and rosette): the polygons of
    the first copy are the first half of the shapes of the cell."""
    (W, H), shapes = T.tile_shapes(svg, cells=[0])
    n = len(shapes) // 2
    return profile([p for shape in shapes[:n] for p in shape], int(W), int(H))


def committed_profiles():
    """name -> profile of the tiles the site ships (the defaults of the four generators)."""
    import make_cross
    import make_damask
    import make_lattice
    import make_rosette
    out = {}
    svg, info = make_cross.build()
    out["front-cross"] = profile(info["polys"], info["W"], info["H"])
    svg, info = make_damask.build()
    out["damask"] = profile(info["polys"], info["W"], info["H"])
    svg, info = make_rosette.build()
    out["rosette"] = profile(info["polys"], info["W"], info["H"])
    out["lattice"] = profile(make_lattice.copy_polys(), make_lattice.W, make_lattice.H)
    return out


if __name__ == "__main__":
    if sys.argv[1:2] == ["--file"]:
        for path in sys.argv[2:]:
            with open(path) as f:
                print(format_profile(os.path.basename(path), file_profile(f.read())))
    else:
        want = sys.argv[1:]
        for name, p in committed_profiles().items():
            if not want or name in want:
                print(format_profile(name, p))
