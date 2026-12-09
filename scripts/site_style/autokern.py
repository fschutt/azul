#!/usr/bin/env python3
"""autokern.py <in.ttf> <out.ttf> [--dump]

Calmet UI has 27 kerning pairs and none of the pairs capitals need (W A, A V, T A, L T, ...), so all-capital headings
show gaps ("W ASM CI"). This writes a copy of the font with kerning for every pair of a capital followed by a capital or
a lowercase letter, measured from the outlines:

  * both glyphs are sampled in rows from the baseline to the cap height (a row only counts where both have ink),
  * the gap of a row is (advance - right edge of the left glyph's ink) + (left edge of the right glyph's ink),
  * the pair's gap is the smallest gap of any row (the closest approach: for a T and a straight H it is the bar end, for a W and an A
    it is a diagonal); H H is the reference (stems side by side, designed to sit right),
  * where the pair's gap is larger than that of H H it gets 40 percent of the difference as negative kerning: at most 130 units,
    nothing below 12 units (a deep open space, like under the bar of a T, is only partly closed up, as type designers do).

The pairs go into one new lookup that the font's kern feature runs after its own (pairs the font already kerns are left alone).
Only pairs with an open or diagonal letter (A F K L P R T V W X Y before anything, or any capital before A T V W X Y) are touched. Needs fontTools (pip wheel). Preview only: the font's licence for a modified copy is not checked."""
import glob
import math
import sys

try:
    import fontTools  # noqa: F401  (pip install fonttools)
except ImportError:  # a wheel next to the script folder, for a machine without the package
    sys.path.insert(0, glob.glob(__import__("os").path.join(__import__("os").path.dirname(__file__), "..", "fonttools-*.whl"))[0])
from fontTools.ttLib import TTFont
from fontTools.pens.basePen import BasePen
from fontTools.otlLib.builder import buildPairPosGlyphsSubtable
from fontTools.ttLib.tables import otTables as ot
from fontTools.otlLib.builder import buildValue

src, dst = sys.argv[1], sys.argv[2]
dump = "--dump" in sys.argv


class Poly(BasePen):
    def __init__(self, gs):
        super().__init__(gs)
        self.edges = []
        self.cur = None
        self.start = None

    def _moveTo(self, p):
        self.cur = self.start = p

    def _lineTo(self, p):
        self.edges.append((self.cur, p))
        self.cur = p

    def _curveToOne(self, a, b, c):
        p0 = self.cur
        n = 10
        prev = p0
        for i in range(1, n + 1):
            t = i / n
            mt = 1 - t
            x = mt ** 3 * p0[0] + 3 * mt * mt * t * a[0] + 3 * mt * t * t * b[0] + t ** 3 * c[0]
            y = mt ** 3 * p0[1] + 3 * mt * mt * t * a[1] + 3 * mt * t * t * b[1] + t ** 3 * c[1]
            self.edges.append((prev, (x, y)))
            prev = (x, y)
        self.cur = c

    def _qCurveToOne(self, a, c):
        p0 = self.cur
        n = 8
        prev = p0
        for i in range(1, n + 1):
            t = i / n
            mt = 1 - t
            x = mt * mt * p0[0] + 2 * mt * t * a[0] + t * t * c[0]
            y = mt * mt * p0[1] + 2 * mt * t * a[1] + t * t * c[1]
            self.edges.append((prev, (x, y)))
            prev = (x, y)
        self.cur = c

    def _closePath(self):
        if self.cur != self.start:
            self.edges.append((self.cur, self.start))
        self.cur = self.start

    _endPath = _closePath


font = TTFont(src)
gs = font.getGlyphSet()
cmap = font.getBestCmap()
cap_h = getattr(font["OS/2"], "sCapHeight", 0) or 700
STEP = 10
ROWS = list(range(0, int(cap_h) + 1, STEP))
profile = {}


def prof(name):
    if name in profile:
        return profile[name]
    pen = Poly(gs)
    gs[name].draw(pen)
    left, right = {}, {}
    for y in ROWS:
        yy = y + 0.5
        xs = []
        for (x1, y1), (x2, y2) in pen.edges:
            if (y1 <= yy < y2) or (y2 <= yy < y1):
                xs.append(x1 + (yy - y1) * (x2 - x1) / (y2 - y1))
        if xs:
            left[y] = min(xs)
            right[y] = max(xs)
    profile[name] = (left, right, font["hmtx"][name][0])
    return profile[name]


def optical_gap(a, b, clamp=None):
    la, ra, adv = prof(a)
    lb, rb, _ = prof(b)
    vals = [adv - ra[y] + lb[y] for y in ROWS if y in ra and y in lb]
    if len(vals) < 4:
        return None
    return min(vals)


# H H is the reference: two straight stems, the gap that the designer meant to be even
la, ra, adva = prof(cmap[ord("H")])
lb, rb, _ = prof(cmap[ord("H")])
g0 = min(adva - ra[y] + lb[y] for y in ROWS if y in ra and y in lb)
CLAMP = None
FACTOR, MAXK, MINK = 0.4, 130, 12

existing = set()
gpos = font["GPOS"].table
kern_feats = [fr.Feature for fr in gpos.FeatureList.FeatureRecord if fr.FeatureTag == "kern"]
for feat in kern_feats:
    for i in feat.LookupListIndex:
        for st in gpos.LookupList.Lookup[i].SubTable:
            if st.LookupType == 9:
                st = st.ExtSubTable
            if getattr(st, "Format", 0) == 1:
                for g, ps in zip(st.Coverage.glyphs, st.PairSet):
                    for pv in ps.PairValueRecord:
                        existing.add((g, pv.SecondGlyph))

caps = [cmap[c] for c in range(ord("A"), ord("Z") + 1) if c in cmap]
lows = [cmap[c] for c in range(ord("a"), ord("z") + 1) if c in cmap]
# Only the classic pairs: a glyph with an open or diagonal side next to something (A F K L P R T V W X Y first; A T V W X Y second).
# Two straight-sided letters (H H, U N, O D) are left alone, however the measure comes out.
OPEN_FIRST = set(cmap[ord(c)] for c in "AFKLPRTVWXY")
OPEN_SECOND = set(cmap[ord(c)] for c in "ATVWXY")
pairs = {}
for a in caps:
    for b in caps + lows:
        if (a, b) in existing:
            continue
        if not (a in OPEN_FIRST or (b in OPEN_SECOND and b in caps)):
            continue
        e = optical_gap(a, b, CLAMP)
        if e is None:
            continue
        d = e - g0
        if d < MINK / FACTOR:
            continue
        k = -min(MAXK, int(round(FACTOR * d / 2.0)) * 2)
        if k <= -MINK:
            pairs[(a, b)] = k
# The A and the round capitals (C G O Q) leave an open triangle between them that the row measure does not see
# ("STOR AGE"): the A before a round capital closes up by at least 70 units, a round capital before the A by 30,
# and the R or K (their leg kicks out at the baseline, where the row measure looks) before the A by 40.
ROUND_NEXT_TO_A = ((("A", "CGOQ"), -70), (("CGOQ", "A"), -30), (("RK", "A"), -40))
for (firsts, seconds), want in ROUND_NEXT_TO_A:
    for a_c in firsts:
        for b_c in seconds:
            pair = (cmap[ord(a_c)], cmap[ord(b_c)])
            if pair not in existing and pairs.get(pair, 0) > want:
                pairs[pair] = want
print("%s: H H gap %.1f, %d pairs" % (src, g0, len(pairs)))
if dump:
    for name in ("WA", "AW", "AV", "VA", "TA", "AT", "AY", "YA", "LT", "LV", "PA", "FA", "To", "Ta", "Wa", "Yo", "Vo", "HH", "AU", "OD", "WE", "RT", "AO", "TO", "LY", "KA"):
        a, b = cmap[ord(name[0])], cmap[ord(name[1])]
        print(" ", name, pairs.get((a, b), 0))
    if "--dump-only" in sys.argv:
        sys.exit(0)

# one new lookup, run after the font's own kern lookup
rec = {k: (buildValue({"XAdvance": v}), None) for k, v in pairs.items()}
sub = buildPairPosGlyphsSubtable(rec, font.getReverseGlyphMap(), valueFormat1=0x4, valueFormat2=0)
lk = ot.Lookup()
lk.LookupType = 2
lk.LookupFlag = 0
lk.SubTable = [sub]
lk.SubTableCount = 1
gpos.LookupList.Lookup.append(lk)
gpos.LookupList.LookupCount = len(gpos.LookupList.Lookup)
new_index = gpos.LookupList.LookupCount - 1
for feat in kern_feats:
    feat.LookupListIndex.append(new_index)
    feat.LookupCount = len(feat.LookupListIndex)
font.save(dst)
print("wrote", dst)
