#!/usr/bin/env python3
"""fix_italic.py <in.ttf> <out.ttf>

Mends three faults of the italic of Calmet UI, the face traced from the 1732 print of Calmet's Commentaire litteral.
Every amount is measured on the outlines of the font itself. None is typed in.

  1. The ligatures f_f_i and f_l sit too far to the right. The hook of an f hangs to the left of the pen position, under the
     letter before it. In f, f_f and f_i it does (left side bearing -167 to -194). In f_f_i and f_l it was drawn inside the
     advance (+11 and +8). So "Office" and "reflect" had a gap of 0.15 to 0.19 em before the ligature. The script measures the extra
     room before the ligature against its sibling (f_f_i against f_f, f_l against f_i): the median, over all letters, of the smallest
     gap on any row of ink. The outline moves left by that amount, and the advance shrinks by the same amount. The room after the
     ligature stays as it was.
  2. The capital O leans a fraction of what the other capitals lean. Its slant is 0.08. The capitals B C E H I K M N R S T U X Y Z
     have a median of 0.29. The script shears the O about the middle of the cap height until its slant is that median. The shear
     widens the ink, so the O is narrowed to its old width again. Side bearings and advance stay. The dieresis of Odieresis moves
     with the O.
  3. f_f_l is the glyph of the upright Regular: the same outline, the same advance. In an italic line "baffle" came out upright
     between two slanted letters. The script removes the rule f f l -> f_f_l of the liga feature. The letters are set as f_f and l.

Order of the build: the unkerned face, this script, then autokern.py (it measures the pairs of the O on the outline it gets).
Needs fontTools (pip wheel)."""
import statistics
import sys

from fontTools.pens.basePen import BasePen
from fontTools.pens.statisticsPen import StatisticsPen
from fontTools.ttLib import TTFont

STEP = 10
LIGATURES = (("f_f_i", "f_f"), ("f_l", "f_i"))
SLANT_CAPITALS = "BCEHIKMNRSTUXYZ"
LETTERS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"


class Edges(BasePen):
    """The outline as straight edges (curves cut in pieces), for the rows of ink."""

    def __init__(self, glyph_set):
        super().__init__(glyph_set)
        self.edges = []
        self.cur = None
        self.start = None

    def _moveTo(self, p):
        self.cur = self.start = p

    def _lineTo(self, p):
        self.edges.append((self.cur, p))
        self.cur = p

    def _curveToOne(self, a, b, c):
        p0, prev = self.cur, self.cur
        for i in range(1, 11):
            t = i / 10
            m = 1 - t
            q = (m ** 3 * p0[0] + 3 * m * m * t * a[0] + 3 * m * t * t * b[0] + t ** 3 * c[0],
                 m ** 3 * p0[1] + 3 * m * m * t * a[1] + 3 * m * t * t * b[1] + t ** 3 * c[1])
            self.edges.append((prev, q))
            prev = q
        self.cur = c

    def _qCurveToOne(self, a, c):
        p0, prev = self.cur, self.cur
        for i in range(1, 9):
            t = i / 8
            m = 1 - t
            q = (m * m * p0[0] + 2 * m * t * a[0] + t * t * c[0], m * m * p0[1] + 2 * m * t * a[1] + t * t * c[1])
            self.edges.append((prev, q))
            prev = q
        self.cur = c

    def _closePath(self):
        if self.cur != self.start:
            self.edges.append((self.cur, self.start))
        self.cur = self.start

    _endPath = _closePath


def rows(font, name, ys):
    """{y: (left edge of the ink, right edge of the ink)} of a glyph, for the rows it has ink on."""
    glyph_set = font.getGlyphSet()
    pen = Edges(glyph_set)
    glyph_set[name].draw(pen)
    out = {}
    for y in ys:
        yy = y + 0.5
        xs = [x1 + (yy - y1) * (x2 - x1) / (y2 - y1) for (x1, y1), (x2, y2) in pen.edges if (y1 <= yy < y2) or (y2 <= yy < y1)]
        if xs:
            out[y] = (min(xs), max(xs))
    return out


def smallest_gap(font, left, right, ys):
    """The smallest gap between two glyphs set side by side, over the rows both have ink on (as autokern.py measures it)."""
    a, b = rows(font, left, ys), rows(font, right, ys)
    adv = font["hmtx"][left][0]
    gaps = [adv - a[y][1] + b[y][0] for y in ys if y in a and y in b]
    return min(gaps) if len(gaps) >= 4 else None


def slant(font, name):
    glyph_set = font.getGlyphSet()
    pen = StatisticsPen(glyphset=glyph_set)
    glyph_set[name].draw(pen)
    return pen.slant


def move(font, name, a=1.0, k=0.0, y0=0.0, c=0.0):
    """Maps the points of a simple glyph x -> a * x + k * (y - y0) + c (y stays). Returns the new box (xMin, xMax)."""
    glyf = font["glyf"]
    glyph = glyf[name]
    coords = glyph.coordinates
    for i in range(len(coords)):
        x, y = coords[i]
        coords[i] = (round(a * x + k * (y - y0) + c), y)
    glyph.recalcBounds(glyf)
    return glyph.xMin, glyph.xMax


def fix_ligature(font, lig, sibling, cmap):
    ys = list(range(0, int(font["OS/2"].sCapHeight) + 1, STEP))
    extra = []
    for ch in LETTERS:
        g = cmap.get(ord(ch))
        a, b = smallest_gap(font, g, lig, ys), smallest_gap(font, g, sibling, ys)
        if a is not None and b is not None:
            extra.append(a - b)
    dx = round(statistics.median(extra))
    adv, _ = font["hmtx"][lig]
    xmin, _ = move(font, lig, c=-dx)
    font["hmtx"][lig] = (adv - dx, xmin)
    print("  %s: %d units too far right (letters %d..%d), advance %d -> %d" % (lig, dx, min(extra), max(extra), adv, adv - dx))
    return dx


def lean_o(font, k, mid, width, original):
    """Puts the O back to its first outline, shears it by k, narrows it to `width`. Returns (a, cx, slant)."""
    glyph = font["glyf"]["O"]
    glyph.coordinates = type(original)(original)
    xmin, xmax = move(font, "O", k=k, y0=mid)
    a = width / (xmax - xmin)
    cx = (xmin + xmax) / 2
    move(font, "O", a=a, c=cx - a * cx)
    return a, cx, slant(font, "O")


def fix_o(font, cmap):
    glyf = font["glyf"]
    cap = font["OS/2"].sCapHeight
    target = statistics.median(slant(font, cmap[ord(c)]) for c in SLANT_CAPITALS)
    now = slant(font, "O")
    adv, lsb = font["hmtx"]["O"]
    old = glyf["O"]
    width = old.xMax - old.xMin
    mid = cap / 2
    original = old.coordinates.copy()
    # The shear widens the ink, and italic capitals are narrower than upright ones, so the ink is narrowed to its old width again:
    # x -> a * (x + k * (y - mid)) + c. k is found by bisection so that the slant of the result is the median of the capitals.
    lo, hi = 0.0, 1.0
    for _ in range(20):
        k = (lo + hi) / 2
        if lean_o(font, k, mid, width, original)[2] < target:
            lo = k
        else:
            hi = k
    a, cx, got = lean_o(font, (lo + hi) / 2, mid, width, original)
    k = (lo + hi) / 2
    # c of the narrowing keeps the centre; the left side bearing of the old O is put back, so that the advance and the room around stay
    shift = lsb - old.xMin
    move(font, "O", c=shift)
    # Odieresis = O + dieresis: the mark follows the top of the letter
    comp = glyf["Odieresis"]
    for c in comp.components:
        if c.glyphName == "dieresis":
            d = glyf["dieresis"]
            my = c.y + (d.yMin + d.yMax) / 2
            mx = c.x + (d.xMin + d.xMax) / 2
            c.x += round(a * (mx + k * (my - mid)) + (cx - a * cx) + shift - mx)
    comp.recalcBounds(glyf)
    font["hmtx"]["Odieresis"] = (adv, comp.xMin)
    print("  O: slant %.3f -> %.3f (the capitals' median %.3f), shear %.3f, ink %d wide as before, advance %d" % (now, slant(font, "O"), target, k, width, adv))


def drop_ffl(font):
    gsub = font["GSUB"].table
    removed = 0
    for lookup in gsub.LookupList.Lookup:
        for st in lookup.SubTable:
            if lookup.LookupType == 7:
                st = st.ExtSubTable
            for first, ligs in getattr(st, "ligatures", {}).items():
                keep = [lg for lg in ligs if lg.LigGlyph != "f_f_l"]
                removed += len(ligs) - len(keep)
                st.ligatures[first] = keep
    print("  f_f_l: %d rule removed" % removed)


if __name__ == "__main__":
    src, dst = sys.argv[1], sys.argv[2]
    font = TTFont(src)
    cmap = font.getBestCmap()
    print(src)
    for lig, sibling in LIGATURES:
        fix_ligature(font, lig, sibling, cmap)
    fix_o(font, cmap)
    drop_ffl(font)
    font.save(dst)
    print("wrote", dst)
