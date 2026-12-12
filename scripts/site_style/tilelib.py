"""tilelib.py: what the band tile generators of scripts/site_style share (make_brocade.py, make_fleur.py, make_cross.py,
make_damask.py, make_rosette.py, make_lattice.py). Needs numpy.

  * the stamp (light, shade, rim, faint body), drawn in px of the displayed tile, or in the design units of make_brocade.py;
  * a path reader that flattens M L H V C S Q T A Z to polygons, so that the geometry of a tile can be measured;
  * an even-odd rasteriser and the exact distance between two sets of polygons;
  * the writer of a tile: nine copies of the cell inside one filter, so that the stamp is seamless over the tile edge.

The tile is as large as it is shown: its viewBox is in px, so the rim is as thin as on the other bands. The ink strength, light, shade
and rim are the environment variables of make_brocade.py (BODY_A, LIGHT_A, SHADE_A, RIM)."""
import gzip
import math
import os
import re

import numpy as np

INK = "#c6b279"
BODY_A = os.environ.get("BODY_A", "0.10")
LIGHT_A = os.environ.get("LIGHT_A", "0.08")
SHADE_A = os.environ.get("SHADE_A", "0.10")
RIM_DESIGN = float(os.environ.get("RIM", "0.6"))       # in the units of an 88 unit tile shown at 72 px
RIM = RIM_DESIGN * 72.0 / 88.0                          # px
BLUR = 0.35 * 72.0 / 88.0                               # px
MAX_TILE_BYTES = 60000                                  # the Pages artifact is near its limit

HERE = os.path.dirname(os.path.abspath(__file__))


def num(v, signed_zero=False):
    """A number with at most two decimals and no trailing zeros. A value that rounds to zero is "0". With `signed_zero` a small negative
    value stays "-0": the tiles of make_brocade.py were written so, and their bytes do not change."""
    s = ("%.2f" % v).rstrip("0").rstrip(".")
    return "0" if s == "-0" and not signed_zero else s


# ------------------------------------------------------------------------------------------------ the stamp and the tile
def stamp_filter_svg(x, y, w, h, rim, blur, shade_a, light_a, ink, body_a):
    """The filter of the stamp over the region (x, y, w, h). The offset of the rims, the blur and the strengths are text already, so that
    a script writes them as it always did: make_brocade.py in design units ("0.6"), the others in px ("0.491")."""
    return ('<filter id="st" filterUnits="userSpaceOnUse" x="%d" y="%d" width="%d" height="%d" color-interpolation-filters="sRGB">'
            '<feOffset in="SourceAlpha" dx="%s" dy="%s" result="down"/>'
            '<feOffset in="SourceAlpha" dx="-%s" dy="-%s" result="up"/>'
            '<feComposite in="SourceAlpha" in2="down" operator="out" result="tl"/>'
            '<feComposite in="SourceAlpha" in2="up" operator="out" result="br"/>'
            '<feFlood flood-color="#000" flood-opacity="%s"/><feComposite in2="tl" operator="in" result="shade0"/>'
            '<feGaussianBlur in="shade0" stdDeviation="%s" result="shade"/>'
            '<feFlood flood-color="#fff" flood-opacity="%s"/><feComposite in2="br" operator="in" result="light0"/>'
            '<feGaussianBlur in="light0" stdDeviation="%s" result="light"/>'
            '<feFlood flood-color="%s" flood-opacity="%s"/><feComposite in2="SourceAlpha" operator="in" result="body"/>'
            '<feMerge><feMergeNode in="body"/><feMergeNode in="shade"/><feMergeNode in="light"/></feMerge>'
            '</filter>') % (x, y, w, h, rim, rim, rim, rim, shade_a, blur, light_a, blur, ink, body_a)


def stamp_filter(W, H):
    """The filter of the other bands, over the region of the nine copies of a W x H tile."""
    return stamp_filter_svg(-W, -H, 3 * W, 3 * H, "%.3f" % RIM, "%.3f" % BLUR, SHADE_A, LIGHT_A, INK, BODY_A)


def tile_svg(W, H, defs, cell, stamp=None):
    """The tile: `cell` (SVG of one W x H cell, in px) drawn nine times inside the filter, the viewBox is the middle one. `stamp` is
    the filter (the stamp of the tile by default)."""
    uses = "".join('<use href="#cell" x="%d" y="%d"/>' % (i * W, j * H) for i in (-1, 0, 1) for j in (-1, 0, 1))
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" width="%d" height="%d"><defs>%s<g id="cell" fill="#fff">%s</g>%s</defs>'
            '<g filter="url(#st)">%s</g></svg>\n' % (W, H, W, H, defs, cell, stamp or stamp_filter(W, H), uses))


def sizes(svg_text):
    """(raw bytes, gzipped bytes) of a tile."""
    b = svg_text.encode()
    return len(b), len(gzip.compress(b, 9, mtime=0))


# ------------------------------------------------------------------------------------------------ paths
_TOKEN = re.compile(r"[MmLlHhVvCcSsQqTtAaZz]|[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?")


def _arc_points(x0, y0, rx, ry, rot, large, sweep, x1, y1, step):
    if rx == 0 or ry == 0:
        return [(x1, y1)]
    phi = math.radians(rot)
    c, s = math.cos(phi), math.sin(phi)
    dx, dy = (x0 - x1) / 2, (y0 - y1) / 2
    xp, yp = c * dx + s * dy, -s * dx + c * dy
    rx, ry = abs(rx), abs(ry)
    lam = xp * xp / rx / rx + yp * yp / ry / ry
    if lam > 1:
        rx, ry = rx * math.sqrt(lam), ry * math.sqrt(lam)
    num_ = rx * rx * ry * ry - rx * rx * yp * yp - ry * ry * xp * xp
    den = rx * rx * yp * yp + ry * ry * xp * xp
    co = math.sqrt(max(0.0, num_ / den)) * (-1 if large == sweep else 1)
    cxp, cyp = co * rx * yp / ry, -co * ry * xp / rx
    cx, cy = c * cxp - s * cyp + (x0 + x1) / 2, s * cxp + c * cyp + (y0 + y1) / 2

    def ang(ux, uy, vx, vy):
        a = math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)
        return a
    t1 = ang(1, 0, (xp - cxp) / rx, (yp - cyp) / ry)
    dt = ang((xp - cxp) / rx, (yp - cyp) / ry, (-xp - cxp) / rx, (-yp - cyp) / ry)
    if not sweep and dt > 0:
        dt -= 2 * math.pi
    elif sweep and dt < 0:
        dt += 2 * math.pi
    n = max(6, int(abs(dt) * max(rx, ry) / step))
    pts = []
    for i in range(1, n + 1):
        t = t1 + dt * i / n
        ex, ey = rx * math.cos(t), ry * math.sin(t)
        pts.append((c * ex - s * ey + cx, s * ex + c * ey + cy))
    return pts


def flatten(d, step=0.5):
    """The closed polygons (lists of (x, y)) of a path `d`; curves are cut into pieces of about `step` units."""
    tok = _TOKEN.findall(d)
    i, polys, cur = 0, [], []
    x = y = sx = sy = 0.0
    cmd, last_c, last_q = None, None, None

    def take(n):
        nonlocal i
        v = [float(t) for t in tok[i:i + n]]
        i += n
        return v
    while i < len(tok):
        if tok[i].isalpha():
            cmd = tok[i]
            i += 1
            if cmd in "Zz":
                if cur:
                    polys.append(cur)
                cur, x, y = [], sx, sy
                last_c = last_q = None
                continue
        rel = cmd.islower()
        C = cmd.upper()
        ox, oy = (x, y) if rel else (0.0, 0.0)
        if C == "M":
            a, b = take(2)
            if cur:
                polys.append(cur)
            x, y = a + ox, b + oy
            sx, sy = x, y
            cur = [(x, y)]
            cmd = "l" if rel else "L"
            last_c = last_q = None
        elif C == "L":
            a, b = take(2)
            x, y = a + ox, b + oy
            cur.append((x, y))
            last_c = last_q = None
        elif C == "H":
            a, = take(1)
            x = a + ox
            cur.append((x, y))
            last_c = last_q = None
        elif C == "V":
            b, = take(1)
            y = b + oy
            cur.append((x, y))
            last_c = last_q = None
        elif C in "CS":
            if C == "C":
                x1, y1, x2, y2, x3, y3 = take(6)
                x1, y1 = x1 + ox, y1 + oy
            else:
                x2, y2, x3, y3 = take(4)
                x1, y1 = (2 * x - last_c[0], 2 * y - last_c[1]) if last_c else (x, y)
            x2, y2, x3, y3 = x2 + ox, y2 + oy, x3 + ox, y3 + oy
            n = max(6, int((math.hypot(x1 - x, y1 - y) + math.hypot(x2 - x1, y2 - y1) + math.hypot(x3 - x2, y3 - y2)) / step))
            for k in range(1, n + 1):
                t = k / n
                u = 1 - t
                cur.append((u ** 3 * x + 3 * u * u * t * x1 + 3 * u * t * t * x2 + t ** 3 * x3,
                            u ** 3 * y + 3 * u * u * t * y1 + 3 * u * t * t * y2 + t ** 3 * y3))
            last_c, last_q = (x2, y2), None
            x, y = x3, y3
        elif C in "QT":
            if C == "Q":
                x1, y1, x2, y2 = take(4)
                x1, y1 = x1 + ox, y1 + oy
            else:
                x2, y2 = take(2)
                x1, y1 = (2 * x - last_q[0], 2 * y - last_q[1]) if last_q else (x, y)
            x2, y2 = x2 + ox, y2 + oy
            n = max(5, int((math.hypot(x1 - x, y1 - y) + math.hypot(x2 - x1, y2 - y1)) / step))
            for k in range(1, n + 1):
                t = k / n
                u = 1 - t
                cur.append((u * u * x + 2 * u * t * x1 + t * t * x2, u * u * y + 2 * u * t * y1 + t * t * y2))
            last_q, last_c = (x1, y1), None
            x, y = x2, y2
        elif C == "A":
            rx, ry, rot = take(3)
            large, sweep = int(float(tok[i])), int(float(tok[i + 1]))
            i += 2
            a, b = take(2)
            x2, y2 = a + ox, b + oy
            cur.extend(_arc_points(x, y, rx, ry, rot, large, sweep, x2, y2, step))
            x, y = x2, y2
            last_c = last_q = None
        else:
            raise ValueError("path command %r" % cmd)
    if cur:
        polys.append(cur)
    return [np.array(p, float) for p in polys if len(p) >= 3]


def read_symbol(path):
    """(viewBox (x, y, w, h), d) of an SVG file that holds ONE path with no transform: the one-file swap of a symbol."""
    with open(path) as f:
        s = f.read()
    vb = [float(v) for v in re.search(r'viewBox="([^"]+)"', s).group(1).replace(",", " ").split()]
    ds = re.findall(r'<path[^>]*?\sd="([^"]+)"', s)
    if len(ds) != 1 or "transform" in s:
        raise ValueError("%s: one <path d> and no transform, please (%d paths)" % (path, len(ds)))
    return vb, ds[0]


def poly_d(polys, k=1.0, dx=0.0, dy=0.0, sep="L", signed_zero=False):
    """Polygons (arrays) as an `M L Z` path in px: (p * k + (dx, dy)), two decimals, the points `sep` apart (see `num` for signed_zero)."""
    out = []
    for p in polys:
        q = p * k + np.array([dx, dy])
        out.append("M" + sep.join("%s,%s" % (num(a, signed_zero), num(b, signed_zero)) for a, b in q) + "Z")
    return "".join(out)


# ------------------------------------------------------------------------------------------------ geometry
def bbox(polys):
    a = np.concatenate(polys)
    return a[:, 0].min(), a[:, 1].min(), a[:, 0].max(), a[:, 1].max()


def area_evenodd(polys, res=8):
    """Area of the even-odd union of the polygons, from a raster of `res` samples per unit."""
    return float(rasterise(polys, bbox(polys), res).sum()) / res / res


def rasterise(polys, box, res):
    """Even-odd mask of the polygons over box=(x0, y0, x1, y1), `res` samples per unit, sample centres."""
    x0, y0, x1, y1 = box
    w, h = int(math.ceil((x1 - x0) * res)), int(math.ceil((y1 - y0) * res))
    diff = np.zeros((h, w + 1), np.int32)
    yc = y0 + (np.arange(h) + 0.5) / res
    for p in polys:
        q = np.roll(p, -1, axis=0)
        for (ax, ay), (bx, by) in zip(p, q):
            if ay == by:
                continue
            lo, hi = (ay, by) if ay < by else (by, ay)
            r0 = max(0, int(math.ceil((lo - y0) * res - 0.5)))
            r1 = min(h, int(math.ceil((hi - y0) * res - 0.5)))
            if r1 <= r0:
                continue
            rows = np.arange(r0, r1)
            xs = ax + (yc[rows] - ay) * (bx - ax) / (by - ay)
            cols = np.clip(np.ceil((xs - x0) * res - 0.5).astype(int), 0, w)
            np.add.at(diff, (rows, cols), 1)
    return (np.cumsum(diff, axis=1)[:, :w] & 1).astype(bool)


def _point_seg(px, py, ax, ay, bx, by):
    """Distances of points (arrays, shape (n, 1)) to segments (shape (1, m))."""
    dx, dy = bx - ax, by - ay
    l2 = dx * dx + dy * dy
    t = np.where(l2 > 0, ((px - ax) * dx + (py - ay) * dy) / np.where(l2 > 0, l2, 1), 0)
    t = np.clip(t, 0, 1)
    return np.hypot(px - (ax + t * dx), py - (ay + t * dy))


def _segments(polys):
    out = []
    for p in polys:
        q = np.roll(p, -1, axis=0)
        out.append(np.concatenate([p, q], axis=1))
    return np.concatenate(out)


def min_distance(polys_a, polys_b):
    """The exact smallest distance between the outlines of two polygon sets (0 when two edges cross)."""
    A, B = _segments(polys_a), _segments(polys_b)
    best = float("inf")
    for i in range(0, len(A), 200):
        a = A[i:i + 200]
        ax, ay, bx, by = (a[:, k][:, None] for k in range(4))
        cx, cy, dx, dy = (B[:, k][None, :] for k in range(4))
        d = np.minimum.reduce([_point_seg(ax, ay, cx, cy, dx, dy), _point_seg(bx, by, cx, cy, dx, dy),
                               _point_seg(cx, cy, ax, ay, bx, by), _point_seg(dx, dy, ax, ay, bx, by)])

        def orient(px, py, qx, qy, rx, ry):
            return (qx - px) * (ry - py) - (qy - py) * (rx - px)
        o1, o2 = orient(ax, ay, bx, by, cx, cy), orient(ax, ay, bx, by, dx, dy)
        o3, o4 = orient(cx, cy, dx, dy, ax, ay), orient(cx, cy, dx, dy, bx, by)
        d = np.where((o1 * o2 < 0) & (o3 * o4 < 0), 0.0, d)
        best = min(best, float(d.min()))
    return best


def lattice_vectors(W, H, reach):
    """The vectors (without the zero) of the half-drop lattice a = (W, 0), b = (W/2, H/2) up to `reach` in x and y, shortest first."""
    out = []
    jmax = int(2 * reach[1] / H) + 1
    for j in range(-jmax, jmax + 1):
        imax = int(reach[0] / W + abs(j) / 2.0) + 1
        for i in range(-imax, imax + 1):
            v = (i * W + j * W / 2.0, j * H / 2.0)
            if (i, j) != (0, 0) and abs(v[0]) <= reach[0] and abs(v[1]) <= reach[1]:
                out.append(v)
    return sorted(out, key=lambda v: math.hypot(*v))


def lattice_gap(polys, W, H):
    """The smallest distance between one copy and any other copy of the half-drop lattice of a W x H tile (two copies per tile)."""
    x0, y0, x1, y1 = bbox(polys)
    reach = (x1 - x0 + W, y1 - y0 + H)
    best = float("inf")
    for vx, vy in lattice_vectors(W, H, reach):
        if vx < 0 or (vx == 0 and vy < 0):
            continue
        best = min(best, min_distance(polys, [p + np.array([vx, vy]) for p in polys]))
    return best


# ------------------------------------------------------------------------------------------------ reading a finished tile
def _matrix(t):
    """The 2x3 matrix (a, b, c, d, e, f) of an SVG transform list (translate, scale, rotate, matrix)."""
    m = np.eye(3)
    for name, args in re.findall(r"(\w+)\(([^)]*)\)", t or ""):
        v = [float(a) for a in re.split(r"[ ,]+", args.strip()) if a]
        n = np.eye(3)
        if name == "translate":
            n[0, 2], n[1, 2] = v[0], (v[1] if len(v) > 1 else 0.0)
        elif name == "scale":
            n[0, 0], n[1, 1] = v[0], (v[1] if len(v) > 1 else v[0])
        elif name == "rotate":
            a = math.radians(v[0])
            n[:2, :2] = [[math.cos(a), -math.sin(a)], [math.sin(a), math.cos(a)]]
            if len(v) == 3:
                n = np.array([[1, 0, v[1]], [0, 1, v[2]], [0, 0, 1]]) @ n @ np.array([[1, 0, -v[1]], [0, 1, -v[2]], [0, 0, 1]])
        elif name == "matrix":
            n[0, 0], n[1, 0], n[0, 1], n[1, 1], n[0, 2], n[1, 2] = v
        else:
            raise ValueError("transform " + name)
        m = m @ n
    return m


def tile_shapes(svg_text, step=0.4, cells=None):
    """((viewBox w, h), shapes): the shapes (each a list of polygons, the even-odd unit of one element) that a finished tile draws
    inside its filter group, in the coordinates of its viewBox. Handles path, circle, g, use (href to an id) and transforms."""
    import xml.etree.ElementTree as ET
    root = ET.fromstring(svg_text)
    strip = lambda tag: tag.split("}")[-1]
    ids = {}
    for el in root.iter():
        if el.get("id"):
            ids[el.get("id")] = el
    vb = [float(v) for v in root.get("viewBox").split()]
    shapes = []

    def walk(el, m):
        tag = strip(el.tag)
        if tag in ("defs", "filter", "title"):
            return
        m = m @ _matrix(el.get("transform"))
        if tag == "path":
            polys = flatten(el.get("d"), step)
        elif tag == "circle":
            cx, cy, r = float(el.get("cx")), float(el.get("cy")), float(el.get("r"))
            a = np.linspace(0, 2 * math.pi, 32, endpoint=False)
            polys = [np.stack([cx + r * np.cos(a), cy + r * np.sin(a)], axis=1)]
        elif tag == "use":
            ref = ids[el.get("href", el.get("{http://www.w3.org/1999/xlink}href")).lstrip("#")]
            off = np.eye(3)
            off[0, 2], off[1, 2] = float(el.get("x", 0)), float(el.get("y", 0))
            walk(ref, m @ off)
            return
        elif tag in ("g", "svg"):
            for ch in el:
                walk(ch, m)
            return
        else:
            return
        out = [(np.c_[p, np.ones(len(p))] @ m.T)[:, :2] for p in polys]
        if out:
            shapes.append(out)
    if cells is not None:
        for i in cells:
            for j in cells:
                off = np.eye(3)
                off[0, 2], off[1, 2] = i * vb[2], j * vb[3]
                walk(ids["cell"], off)
        return (vb[2], vb[3]), shapes
    # only what the tile draws: the group that carries the filter
    for g in root.iter():
        if strip(g.tag) == "g" and g.get("filter"):
            for ch in g:
                walk(ch, np.eye(3))
    return (vb[2], vb[3]), shapes


def tile_mask(svg_text, res=4, cells=None, window=None):
    """The ink mask of a tile (res samples per px) over `window` (x0, y0, x1, y1; the tile itself by default), from its own geometry."""
    (w, h), shapes = tile_shapes(svg_text, cells=cells)
    x0, y0, x1, y1 = window or (0, 0, w, h)
    mask = np.zeros((int(round((y1 - y0) * res)), int(round((x1 - x0) * res))), bool)
    for polys in shapes:
        mask |= rasterise(polys, (x0, y0, x1, y1), res)
    return mask


def tile_coverage(svg_text, res=4):
    """Share of the tile (0..1) that is ink, from its own geometry."""
    return float(tile_mask(svg_text, res).mean())


# ------------------------------------------------------------------------------------------------ drawing: strokes, leaves, buds
def ccw(p):
    """The polygon with positive area (the winding of a solid shape)."""
    return p if _signed_area(p) >= 0 else p[::-1].copy()


def _signed_area(p):
    x, y = p[:, 0], p[:, 1]
    return 0.5 * float(np.dot(x, np.roll(y, -1)) - np.dot(y, np.roll(x, -1)))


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
    return np.array(pts)


def _along(pts, width_of, fix_winding=True):
    """The outline of a stroke along pts: the left side out, the right side back. `fix_winding` turns it to positive area (see `ccw`);
    without it the points stay in the order in which they were walked."""
    n = len(pts) - 1
    left, right = [], []
    for i, (x, y) in enumerate(pts):
        a, b = pts[max(i - 1, 0)], pts[min(i + 1, n)]
        dx, dy = b[0] - a[0], b[1] - a[1]
        d = math.hypot(dx, dy) or 1.0
        nx, ny = -dy / d, dx / d
        w = width_of(i / n)
        left.append((x + nx * w / 2, y + ny * w / 2))
        right.append((x - nx * w / 2, y - ny * w / 2))
    walked = np.array(left + right[::-1])
    return ccw(walked) if fix_winding else walked


def ribbon(pts, wmax, head=0.18, tail_pow=0.9, fix_winding=True):
    """A filled stroke along pts: swells to wmax over the first `head`, thins towards the end."""
    return _along(pts, lambda s: wmax * math.sin(min(s / head, 1.0) * math.pi / 2) * max(1.0 - s, 0.0) ** tail_pow, fix_winding)


def leaf(x, y, th, L, w, bend=0.0, n=20, pow_=0.8, fix_winding=True):
    """A leaf from (x, y) heading th, widest in the middle."""
    pts = tendril(x, y, th, L, [(0, bend), (1, bend * 1.6)], n=n)
    return _along(pts, lambda s: w * math.sin(math.pi * s) ** pow_, fix_winding)


def disc_poly(x, y, r, n=28, ry=None):
    a = np.linspace(0, 2 * math.pi, n, endpoint=False)
    return np.stack([x + r * np.cos(a), y + (ry or r) * np.sin(a)], axis=1)


def mirror_x(p):
    return ccw(p * np.array([-1.0, 1.0]))


def offset_polygon(p, d):
    """The polygon moved inward by d (outward when d < 0) at mitred corners; p is a simple polygon of any winding."""
    s = 1.0 if _signed_area(p) > 0 else -1.0
    out = []
    n = len(p)
    for i in range(n):
        a, b, c = p[i - 1], p[i], p[(i + 1) % n]
        e1, e2 = b - a, c - b
        n1 = np.array([-e1[1], e1[0]]) / (math.hypot(*e1) or 1) * s
        n2 = np.array([-e2[1], e2[0]]) / (math.hypot(*e2) or 1) * s
        m = n1 + n2
        k = 1 + float(np.dot(n1, n2))
        out.append(b + d * m / max(k, 0.2))
    return np.array(out)


def ring(p, width):
    """A closed outline of the given width as two polygons (outer, inner) for an even-odd path."""
    return [ccw(p), ccw(offset_polygon(p, width))[::-1].copy()]


def shapes_svg(shapes):
    """`shapes`: a list of shapes, a shape being a list of polygons (a solid and its holes, even-odd). One <path> each."""
    return "".join('<path fill-rule="evenodd" d="%s"/>' % poly_d(s) for s in shapes)


# ------------------------------------------------------------------------------------------------ the tightest half-drop
def disc(r):
    n = int(math.ceil(r))
    yy, xx = np.mgrid[-n:n + 1, -n:n + 1]
    return [(int(a), int(b)) for a, b in zip(xx.ravel(), yy.ravel()) if a * a + b * b <= r * r]


def grown(mask, r):
    h, w = mask.shape
    n = int(math.ceil(r))
    P = np.pad(mask, n)
    out = np.zeros_like(mask)
    for dx, dy in disc(r):
        out |= P[n + dy:n + dy + h, n + dx:n + dx + w]
    return out


def collides(grown_mask, mask, dx, dy):
    """True when `mask` moved by (dx, dy) cells touches `grown_mask`."""
    h, w = mask.shape
    if abs(dx) >= w or abs(dy) >= h:
        return False
    a = grown_mask[max(0, dy):h + min(0, dy), max(0, dx):w + min(0, dx)]
    b = mask[max(0, -dy):h + min(0, -dy), max(0, -dx):w + min(0, -dx)]
    return bool((a & b).any())


def tightest(polys, gap=1.5, res=8):
    """(W, H) in whole px of the smallest half-drop tile (area W * H, two copies) in which the grown copies (`gap` px, a mask) do
    not touch."""
    x0, y0, x1, y1 = bbox(polys)
    w, h = x1 - x0, y1 - y0
    pad = gap + 1
    box = (x0 - pad, y0 - pad, x1 + pad, y1 + pad)
    A = rasterise(polys, box, res)
    D = grown(A, gap * res)
    best = None
    for W in range(int(0.35 * w), int(w + gap) + 2):
        for H in range(int(0.35 * h), int(2 * (h + gap)) + 2):
            if best and W * H >= best[0] * best[1]:
                break
            ok = True
            for vx, vy in lattice_vectors(W, H, (w + gap + 2, h + gap + 2)):
                if vx < 0 or (vx == 0 and vy < 0):
                    continue
                if collides(D, A, int(round(vx * res)), int(round(vy * res))):
                    ok = False
                    break
            if ok:
                best = (W, H)
                break
    return best


def lattice_gaps(polys, W, H):
    """(gap in the row, gap to every other neighbour): the exact smallest distances between a copy and the copy W to its right, and
    between a copy and all the other copies of the half-drop lattice."""
    x0, y0, x1, y1 = bbox(polys)
    reach = (x1 - x0 + W, y1 - y0 + H)
    row, other = float("inf"), float("inf")
    for vx, vy in lattice_vectors(W, H, reach):
        if vx < 0 or (vx == 0 and vy < 0):
            continue
        d = min_distance(polys, [p + np.array([vx, vy]) for p in polys])
        if vy == 0 and vx == W:
            row = min(row, d)
        else:
            other = min(other, d)
    return row, other


def union_mask(shapes, box, res):
    """The mask of a copy drawn from several shapes (each a list of polygons, even-odd inside the shape, the shapes may overlap)."""
    m = None
    for shape in shapes:
        r = rasterise(shape, box, res)
        m = r if m is None else (m | r)
    return m


def zipper_pitch(shapes, gap_row, gap=1.5, drop=(0.82, 0.90), res=8):
    """(W, H) in whole px of the smallest half-drop tile whose rows are shifted like a hexagonal arrangement: the drop (H / 2) / W
    lies in `drop`, the copies of a row keep `gap_row` px apart and all the other copies `gap` px. `shapes` is one copy, a list of shapes
    (each a list of polygons, even-odd inside it; shapes may overlap). A mask search with the copy grown by the gaps; the exact
    distances are measured afterwards and the margin grows until they hold."""
    polys = [p for shape in shapes for p in shape]
    x0, y0, x1, y1 = bbox(polys)
    w, h = x1 - x0, y1 - y0
    margin = 0.0
    while True:
        gr, go = gap_row + margin, gap + margin
        pad = max(gr, go) + 1
        A = union_mask(shapes, (x0 - pad, y0 - pad, x1 + pad, y1 + pad), res)
        Dr, Do = grown(A, gr * res), grown(A, go * res)
        best = None
        for W in range(int(0.5 * w), int(2.2 * w)):
            for H in range(int(math.ceil(2 * drop[0] * W)), int(2 * drop[1] * W) + 1):
                if best and W * H >= best[0] * best[1]:
                    break
                ok = True
                for vx, vy in lattice_vectors(W, H, (w + max(gr, go) + 2, h + max(gr, go) + 2)):
                    if vx < 0 or (vx == 0 and vy < 0):
                        continue
                    if collides(Dr if (vy == 0 and vx == W) else Do, A, int(round(vx * res)), int(round(vy * res))):
                        ok = False
                        break
                if ok:
                    best = (W, H)
                    break
        if best is not None:
            row, other = lattice_gaps(polys, best[0], best[1])
            if row >= gap_row - 1e-9 and other >= gap - 1e-9:
                return best
        margin += 0.125
