#!/usr/bin/env python3
"""make_brocade.py <out-dir>

Round 7 of the band patterns. After the owner's look at round 6: smaller, less mechanical, no fractals, a little pressed into
the paper like a stamp, and a plain Bavarian lozenge pattern for one product.

Every tile is a self-contained SVG for `background-image` (a filter works there, a `mask-image` cannot carry one):
  * the ornament is drawn as tapered calligraphic strokes (a swoosh is a filled ribbon whose width swells and thins), leaves and
    buds, in one quadrant, and mirrored into the other three, as the medallions of a chasuble are;
  * medallions stand in a half-drop; the second kind is the first one turned a quarter, so the tile is not the same thing twice;
  * the tile is drawn nine times inside one filter (the neighbours), so the stamping is seamless over the tile edge;
  * the filter takes the shape's top-left rim as a shadow and the bottom-right rim as a light (pressed in), plus a faint ink body.
Styles drawn in the spirit of vestment brocade (damask, acanthus, pomegranate), copied from none.
"""
import math
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tilelib  # noqa: E402

out = sys.argv[1]
os.makedirs(out, exist_ok=True)

# The stamp is that of tilelib, in the design units of this script (an 88 unit tile is shown at 72 px). The strengths are written as
# numbers here, not as the text of the environment variable: "0.1" and not "0.10", as in the tiles of doc/templates/patterns.
BODY_A = float(tilelib.BODY_A)
LIGHT_A = float(tilelib.LIGHT_A)
SHADE_A = float(tilelib.SHADE_A)
RIM = tilelib.RIM_DESIGN
GRAIN_A = os.environ.get("GRAIN_A", "0.5")


def f(v):
    """A number of a tile of this script: two decimals at most, and a small negative number is "-0"."""
    return tilelib.num(v, signed_zero=True)


# ------------------------------------------------------------------------------------------------ strokes
tendril = tilelib.tendril


def path_of(poly):
    """A polygon as the path of this script's tiles: `M x,y L x,y ... Z`."""
    return tilelib.poly_d([poly], sep=" L", signed_zero=True)


def ribbon(pts, wmax, head=0.18, tail_pow=0.9):
    """A filled stroke along pts: swells to wmax over the first `head`, thins towards the end."""
    return path_of(tilelib.ribbon(pts, wmax, head, tail_pow, fix_winding=False))


def leaf(x, y, th, L, w, bend=0.0):
    """A leaf is widest in the middle: a symmetric profile."""
    return path_of(tilelib.leaf(x, y, th, L, w, bend, fix_winding=False))


def dot(x, y, r):
    return '<circle cx="%s" cy="%s" r="%s"/>' % (f(x), f(y), f(r))


def point_at(pts, frac):
    i = max(0, min(len(pts) - 1, int(frac * (len(pts) - 1))))
    j = min(i + 1, len(pts) - 1)
    return pts[i], math.atan2(pts[j][1] - pts[i][1], pts[j][0] - pts[i][0])


# ------------------------------------------------------------------------------------------------ medallions
def outward_leaf(x, y, L, w, bend=0.0):
    return leaf(x, y, math.atan2(y, x), L, w, bend)


def quadrant(kind):
    """The ornament of one quadrant (x >= 0, y >= 0, y down) of a medallion about 52 across. Bold shapes: they are seen small.
    The four kinds are the motifs of the app pages: horns, vine, flame and wreath."""
    p = []
    if kind == "horns":
        # four horns round a small ring, like the scrolls of a pinwheel, a leaf on each axis between them
        a = tendril(3.0, 6.0, 0.40, 33, [(0, 0.03), (0.3, 0.0), (0.55, -0.07), (0.8, -0.18), (1.0, -0.62)])
        p.append(ribbon(a, 7.0, head=0.25, tail_pow=1.0))
        (bx, by), th = point_at(a, 0.45)
        p.append(leaf(bx, by, th + 1.25, 11.5, 4.4, -0.05))
        p.append(leaf(1.0, 21.5, math.pi / 2, 5.5, 3.2))
        p.append(leaf(22.5, 1.0, 0.0, 5.5, 3.2))
        p.append(dot(19.5, 17.5, 1.9))
        p.append(dot(3.2, 15.0, 1.4))
    elif kind == "vine":
        # one long S across the quadrant, a leaf pair where it crosses the diagonal, a small scroll and a bud
        a = tendril(2.5, 4.5, 0.62, 44, [(0, 0.09), (0.3, 0.03), (0.5, -0.09), (0.75, -0.05), (1.0, 0.42)])
        p.append(ribbon(a, 6.4, head=0.14, tail_pow=0.8))
        (bx, by), th = point_at(a, 0.5)
        p.append(leaf(bx, by, th - 1.25, 12.0, 4.8, 0.05))
        p.append(leaf(bx, by, th + 1.2, 10.0, 4.2, -0.05))
        (cx, cy), th = point_at(a, 0.2)
        c = tendril(cx, cy, th - 1.05, 14, [(0, 0.0), (0.5, -0.12), (1.0, -0.60)])
        p.append(ribbon(c, 3.8, head=0.3))
        p.append(dot(21.0, 3.5, 1.7))
        p.append(dot(3.0, 21.5, 1.5))
    elif kind == "flame":
        # a broad ogee flame on the axis, a scroll that hugs it and ends in an outward curl
        p.append(leaf(0.0, -2.0, math.pi / 2, 29, 12.0))
        a = tendril(8.5, 24.0, -1.35, 28, [(0, 0.04), (0.4, 0.00), (0.7, -0.10), (1.0, -0.62)])
        p.append(ribbon(a, 5.6, head=0.18, tail_pow=1.0))
        b = tendril(10.0, 7.5, 0.2, 18, [(0, 0.0), (0.5, 0.10), (1.0, 0.58)])
        p.append(ribbon(b, 4.2, head=0.3))
        p.append(leaf(17.0, 15.0, 0.55, 10.0, 4.0, -0.05))
        p.append(dot(22.0, 2.5, 1.6))
    else:  # "wreath": a quarter of a ring of scroll with sprigs that grow outwards
        a = tendril(19.5, 1.0, math.pi / 2 + 0.06, 31, [(0, 0.056), (0.7, 0.056), (1.0, 0.30)])
        p.append(ribbon(a, 6.4, head=0.3, tail_pow=0.8))
        for fr, L, w in ((0.18, 9.5, 3.8), (0.46, 11.5, 4.4), (0.72, 9.0, 3.6)):
            (x, y), th = point_at(a, fr)
            p.append(outward_leaf(x, y, L, w, 0.04))
        p.append(leaf(0.0, 0.0, math.pi / 4, 12, 5.2))
        p.append(dot(26.0, 13.0, 1.5))
    return "".join('<path d="%s"/>' % d if not d.startswith("<") else d for d in p)


def medallion(kind):
    q = quadrant(kind)
    return ('<g id="q_%s">%s</g>' % (kind, q),
            '<use href="#q_%s"/><use href="#q_%s" transform="scale(-1,1)"/><use href="#q_%s" transform="scale(1,-1)"/>'
            '<use href="#q_%s" transform="scale(-1,-1)"/>' % (kind, kind, kind, kind))


def fleuron():
    """A small four-leaf figure for the lozenge between four medallions."""
    g = ""
    for a in (0, 90, 180, 270):
        g += '<path d="%s" transform="rotate(%d)"/>' % (leaf(1.6, 0, 0, 6.2, 2.2), a)
    g += dot(0, 0, 1.2)
    return g


def stamp_filter(T):
    return tilelib.stamp_filter_svg(-T, -T, 3 * T, 3 * T, str(RIM), "0.35", str(SHADE_A), str(LIGHT_A), tilelib.INK, str(BODY_A))


def tile_svg(T, cell_content, name):
    """cell_content: SVG for one tile (drawn in 0..T). Nine copies go inside the filter, the viewBox is the middle one."""
    s = tilelib.tile_svg(T, T, "", cell_content, stamp_filter(T))
    open(os.path.join(out, name), "w").write(s)


def make_medallion_tile(kind, name, T=88):
    defs_q, use_q = medallion(kind)
    h = T / 2
    cell = defs_q.replace('<g id=', '<g id=')  # the quadrant is defined once, inside the cell
    # A in the middle, B (A turned a quarter) at the corners, fleurons on the edge mid-points
    cell_body = (defs_q
                 + '<g transform="translate(%s,%s)">%s</g>' % (f(h), f(h), use_q)
                 + "".join('<g transform="translate(%d,%d) rotate(90)">%s</g>' % (x, y, use_q) for (x, y) in
                           [(0, 0), (T, 0), (0, T), (T, T)])
                 + "".join('<g transform="translate(%s,%s)">%s</g>' % (f(x), f(y), fleuron()) for (x, y) in
                           [(h, 0), (h, T), (0, h), (T, h)]))
    tile_svg(T, cell_body, name)


def make_rauten(name, w=16, h=26, lean=8):
    """Bavarian lozenges (Rauten): a lattice of lozenges, every other one filled, slanted like the Bavarian flag.

    Every row of the lattice is shifted sideways by `lean` against the row above it, so the long diagonal of a lozenge leans by
    atan(lean / h) (17 degrees for 8 and 26) and the two sets of edges have different slopes: the flag's bend and bend sinister.
    A tile must repeat in x and in y: the rows shift by `lean` each, so after `rows` rows the shift is a whole number of widths and
    the tile is `rows` rows high. The filled lozenges stand on the lattice (w*i + lean*j, h*j); neighbours touch at the points."""
    rows = w // math.gcd(w, lean) if lean else 1
    H = h * rows
    one = 'M%s,%s L%s,0 L%s,%s L-%s,0 Z' % (f(-lean / 2), f(-h / 2), f(w / 2), f(lean / 2), f(h / 2), f(w / 2))
    paths = []
    for j in range(-1, rows + 2):
        for i in range(-2, 4):
            cx, cy = w * i + lean * j, h * j
            if cx + w / 2 <= 0 or cx - w / 2 >= w or cy + h / 2 <= 0 or cy - h / 2 >= H:
                continue
            paths.append('<path transform="translate(%s,%s)" d="%s"/>' % (f(cx), f(cy), one))
    body = '<defs>%s</defs>' % stamp_filter(max(w, H))
    open(os.path.join(out, name), "w").write(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" width="%d" height="%d">%s<g filter="url(#st)"><g fill="#fff">%s</g></g></svg>\n'
        % (w, H, w, H, body, "".join(paths)))


def make_grain(name="grain.svg", T=140):
    open(os.path.join(out, name), "w").write((
        '<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d"><filter id="n" x="0" y="0" width="100%%" height="100%%">'
        '<feTurbulence type="fractalNoise" baseFrequency="0.85" numOctaves="2" seed="4" stitchTiles="stitch"/>'
        '<feColorMatrix type="matrix" values="0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  0 0 0 1.1 -0.42"/></filter>'
        '<rect width="100%%" height="100%%" filter="url(#n)" opacity="@G@"/></svg>\n' % (T, T)).replace("@G@", GRAIN_A))


make_medallion_tile("horns", "m1_horns.svg")
make_medallion_tile("vine", "m2_vine.svg")
make_medallion_tile("flame", "m3_flame.svg")
make_medallion_tile("wreath", "m4_wreath.svg")
for k in ("horns", "vine", "flame", "wreath"):
    dq, uq = medallion(k)
    open(os.path.join(out, "dbg_%s.svg" % k), "w").write(
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="-34 -34 68 68" width="340" height="340"><rect x="-34" y="-34" width="68" height="68" fill="#1d4630"/>'
        '<defs>%s</defs><g fill="#c6b279">%s</g></svg>' % (dq, uq))
make_rauten("rauten.svg")
make_grain()
print("written to", out)
