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

out = sys.argv[1]
os.makedirs(out, exist_ok=True)

INK = "#c6b279"      # the gold of the bands' figure
BODY_A = float(os.environ.get("BODY_A", "0.10"))        # strength of the ink (round 8, the tiles in doc/templates/patterns)
LIGHT_A = float(os.environ.get("LIGHT_A", "0.08"))
SHADE_A = float(os.environ.get("SHADE_A", "0.10"))
RIM = float(os.environ.get("RIM", "0.6"))
GRAIN_A = os.environ.get("GRAIN_A", "0.5")


def f(v):
    return ("%.2f" % v).rstrip("0").rstrip(".")


# ------------------------------------------------------------------------------------------------ strokes
def tendril(x, y, th, L, keys, n=56):
    """Points of a curve whose curvature is given by keys (fraction along it, curvature in 1/unit), linear in between."""
    pts = [(x, y)]
    ds = L / n
    for i in range(n):
        s = (i + 0.5) / n
        k = keys[-1][1]
        for (s0, k0), (s1, k1) in zip(keys, keys[1:]):
            if s0 <= s <= s1:
                k = k0 + (k1 - k0) * (s - s0) / max(s1 - s0, 1e-9)
                break
        th += k * ds
        x += ds * math.cos(th)
        y += ds * math.sin(th)
        pts.append((x, y))
    return pts


def ribbon(pts, wmax, head=0.18, tail_pow=0.9, tail_to=0.0):
    """A filled stroke along pts: swells to wmax over the first `head`, thins towards the end."""
    n = len(pts) - 1
    left, right = [], []
    for i, (x, y) in enumerate(pts):
        a = pts[max(i - 1, 0)]
        b = pts[min(i + 1, n)]
        dx, dy = b[0] - a[0], b[1] - a[1]
        d = math.hypot(dx, dy) or 1.0
        nx, ny = -dy / d, dx / d
        s = i / n
        w = wmax * math.sin(min(s / head, 1.0) * math.pi / 2) * max(1.0 - s, 0.0) ** tail_pow
        w = max(w, tail_to)
        left.append((x + nx * w / 2, y + ny * w / 2))
        right.append((x - nx * w / 2, y - ny * w / 2))
    poly = left + right[::-1]
    return "M" + " L".join("%s,%s" % (f(a), f(b)) for a, b in poly) + "Z"


def leaf(x, y, th, L, w, bend=0.0):
    pts = tendril(x, y, th, L, [(0, bend), (1, bend * 1.6)], n=20)
    # a leaf is widest in the middle: a symmetric profile
    n = len(pts) - 1
    left, right = [], []
    for i, (px, py) in enumerate(pts):
        a = pts[max(i - 1, 0)]
        b = pts[min(i + 1, n)]
        dx, dy = b[0] - a[0], b[1] - a[1]
        d = math.hypot(dx, dy) or 1.0
        nx, ny = -dy / d, dx / d
        s = i / n
        ww = w * math.sin(math.pi * s) ** 0.8
        left.append((px + nx * ww / 2, py + ny * ww / 2))
        right.append((px - nx * ww / 2, py - ny * ww / 2))
    poly = left + right[::-1]
    return "M" + " L".join("%s,%s" % (f(a), f(b)) for a, b in poly) + "Z"


def dot(x, y, r):
    return '<circle cx="%s" cy="%s" r="%s"/>' % (f(x), f(y), f(r))


def point_at(pts, frac):
    i = max(0, min(len(pts) - 1, int(frac * (len(pts) - 1))))
    j = min(i + 1, len(pts) - 1)
    return pts[i], math.atan2(pts[j][1] - pts[i][1], pts[j][0] - pts[i][0])


# ------------------------------------------------------------------------------------------------ medallions
def outward_leaf(x, y, L, w, bend=0.0):
    return leaf(x, y, math.atan2(y, x), L, w, bend)


def quadrant(kind, seed=0):
    """The ornament of one quadrant (x >= 0, y >= 0, y down) of a medallion about 52 across. Bold shapes: they are seen small.
    seed 0 is the drawing as designed; another seed bends it a little (curvature, lengths, widths, the angle of the leaves, the dots),
    so that every app page can have its own medallion of the same family."""
    import random
    rng = random.Random("%s-%d" % (kind, seed)) if seed else None

    def J(v, rel=0.12):          # a value, shifted by up to rel of itself
        return v * (1 + rng.uniform(-rel, rel)) if rng else v

    def A(v, d=0.10):            # an angle or an offset, shifted by up to d
        return v + rng.uniform(-d, d) if rng else v

    p = []
    if kind == "horns":
        # four horns round a small ring, like the scrolls of a pinwheel, a leaf on each axis between them
        a = tendril(3.0, A(6.0, 1.2), A(0.40), J(33, .08), [(0, J(0.03, .5)), (0.3, 0.0), (0.55, J(-0.07, .3)), (0.8, J(-0.18, .2)), (1.0, J(-0.62, .15))])
        p.append(ribbon(a, J(7.0), head=0.25, tail_pow=1.0))
        (bx, by), th = point_at(a, A(0.45, .06))
        p.append(leaf(bx, by, th + A(1.25, .15), J(11.5), J(4.4), A(-0.05, .04)))
        p.append(leaf(1.0, 21.5, math.pi / 2, J(5.5), J(3.2)))
        p.append(leaf(22.5, 1.0, 0.0, J(5.5), J(3.2)))
        p.append(dot(A(19.5, 1.5), A(17.5, 1.5), J(1.9)))
        p.append(dot(3.2, A(15.0, 1.5), J(1.4)))
    elif kind == "vine":
        # one long S across the quadrant, a leaf pair where it crosses the diagonal, a small scroll and a bud
        a = tendril(2.5, 4.5, A(0.62, .08), J(44, .06), [(0, J(0.09, .3)), (0.3, 0.03), (0.5, J(-0.09, .3)), (0.75, J(-0.05, .5)), (1.0, J(0.42, .2))])
        p.append(ribbon(a, J(6.4), head=0.14, tail_pow=0.8))
        (bx, by), th = point_at(a, A(0.5, .06))
        p.append(leaf(bx, by, th - A(1.25, .15), J(12.0), J(4.8), 0.05))
        p.append(leaf(bx, by, th + A(1.2, .15), J(10.0), J(4.2), -0.05))
        (cx, cy), th = point_at(a, A(0.2, .05))
        c = tendril(cx, cy, th - A(1.05, .12), J(14), [(0, 0.0), (0.5, J(-0.12, .4)), (1.0, J(-0.60, .15))])
        p.append(ribbon(c, J(3.8), head=0.3))
        p.append(dot(A(21.0, 1.5), A(3.5, 1.0), J(1.7)))
        p.append(dot(A(3.0, 1.0), A(21.5, 1.5), J(1.5)))
    elif kind == "flame":
        # a broad ogee flame on the axis, a scroll that hugs it and ends in an outward curl
        p.append(leaf(0.0, -2.0, math.pi / 2, J(29, .08), J(12.0, .15)))
        a = tendril(A(8.5, 1.0), A(24.0, 1.5), A(-1.35, .10), J(28, .08), [(0, J(0.04, .5)), (0.4, 0.00), (0.7, J(-0.10, .3)), (1.0, J(-0.62, .15))])
        p.append(ribbon(a, J(5.6), head=0.18, tail_pow=1.0))
        b = tendril(A(10.0, 1.0), A(7.5, 1.0), A(0.2, .12), J(18), [(0, 0.0), (0.5, J(0.10, .4)), (1.0, J(0.58, .15))])
        p.append(ribbon(b, J(4.2), head=0.3))
        p.append(leaf(A(17.0, 1.0), A(15.0, 1.0), A(0.55, .15), J(10.0), J(4.0), -0.05))
        p.append(dot(A(22.0, 1.0), A(2.5, .8), J(1.6)))
    else:  # "wreath": a quarter of a ring of scroll with sprigs that grow outwards
        a = tendril(A(19.5, 0.8), 1.0, math.pi / 2 + 0.06, J(31, .06), [(0, J(0.056, .1)), (0.7, J(0.056, .1)), (1.0, J(0.30, .25))])
        p.append(ribbon(a, J(6.4), head=0.3, tail_pow=0.8))
        for fr, L, w in ((0.18, 9.5, 3.8), (0.46, 11.5, 4.4), (0.72, 9.0, 3.6)):
            (x, y), th = point_at(a, A(fr, .05))
            p.append(outward_leaf(x, y, J(L), J(w), A(0.04, .04)))
        p.append(leaf(0.0, 0.0, math.pi / 4, J(12), J(5.2)))
        p.append(dot(A(26.0, 1.0), A(13.0, 1.5), J(1.5)))
    return "".join('<path d="%s"/>' % d if not d.startswith("<") else d for d in p)


def medallion(kind, seed=0):
    q = quadrant(kind, seed)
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
    return (
        '<filter id="st" filterUnits="userSpaceOnUse" x="%d" y="%d" width="%d" height="%d" color-interpolation-filters="sRGB">'
        '<feOffset in="SourceAlpha" dx="@R@" dy="@R@" result="down"/>'
        '<feOffset in="SourceAlpha" dx="-@R@" dy="-@R@" result="up"/>'
        '<feComposite in="SourceAlpha" in2="down" operator="out" result="tl"/>'      # top-left rim
        '<feComposite in="SourceAlpha" in2="up" operator="out" result="br"/>'        # bottom-right rim
        '<feFlood flood-color="#000" flood-opacity="%s"/><feComposite in2="tl" operator="in" result="shade0"/>'
        '<feGaussianBlur in="shade0" stdDeviation="0.35" result="shade"/>'
        '<feFlood flood-color="#fff" flood-opacity="%s"/><feComposite in2="br" operator="in" result="light0"/>'
        '<feGaussianBlur in="light0" stdDeviation="0.35" result="light"/>'
        '<feFlood flood-color="%s" flood-opacity="%s"/><feComposite in2="SourceAlpha" operator="in" result="body"/>'
        '<feMerge><feMergeNode in="body"/><feMergeNode in="shade"/><feMergeNode in="light"/></feMerge>'
        '</filter>' % (-T, -T, 3 * T, 3 * T, SHADE_A, LIGHT_A, INK, BODY_A)).replace('@R@', str(RIM))


def tile_svg(T, cell_content, name):
    """cell_content: SVG for one tile (drawn in 0..T). Nine copies go inside the filter, the viewBox is the middle one."""
    body = '<defs><g id="cell" fill="#fff">%s</g>%s</defs>' % (cell_content, stamp_filter(T))
    uses = "".join('<use href="#cell" x="%d" y="%d"/>' % (i * T, j * T) for i in (-1, 0, 1) for j in (-1, 0, 1))
    s = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" width="%d" height="%d">%s<g filter="url(#st)">%s</g></svg>\n'
         % (T, T, T, T, body, uses))
    open(os.path.join(out, name), "w").write(s)


def make_medallion_tile(kind, name, T=88, seed=0):
    defs_q, use_q = medallion(kind, seed)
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
# One medallion for every app page: the four families, each bent a little differently (APPS=name,name,... in the environment)
KINDS = ("horns", "vine", "flame", "wreath")
for i, app in enumerate([a for a in os.environ.get("APPS", "").split(",") if a]):
    make_medallion_tile(KINDS[i % 4], "app_%s.svg" % app, seed=1 + i // 4)
print("written to", out)
