#!/usr/bin/env python3
"""app_icons.py: draws the icon of every app and renders it to PNG (standard library; PNG needs a rasterizer on PATH).

Each icon is a hand-written SVG drawing (viewBox 0 0 1024 1024, the macOS 11 grid with an 824 body): a squircle tile in the
app's sidebar color with one top light and the shadows, and the app's own object on it. The drawing code below is the source;
the result is committed as `<dir>/icon.svg` next to the app's `app.toml` (doc/app_metadata.md).

    python3 -I scripts/app_icons.py svg [repo root]                 writes <dir>/icon.svg of every app from the drawing code
    python3 -I scripts/app_icons.py png <out dir> [sizes] [root]    reads <dir>/icon.svg, writes <out>/<slug>-<size>.png and
                                                                    <out>/index.html; sizes default to 1024,512,256,64,32,16
    python3 -I scripts/app_icons.py window [package ...]            writes <dir>/icon.png, the picture a program carries for its windows
                                                                    and the Dock when it runs without a package (committed)
    python3 -I scripts/app_icons.py build <out dir> [package ...]   every picture the packages of all systems need, drawn once
    python3 -I scripts/app_icons.py files <macos|windows|linux|android|ios> <package> <out dir>
                                                                    the icon files of one app for one system: AppIcon.icns, app.ico,
                                                                    share/icons/hicolor, the mipmaps, the AppIcon pictures

A picture is drawn by the first of resvg, rsvg-convert, Chrome, Brave or Edge (headless) or Inkscape that runs; AZ_APP_ICONS names the
folder of a `build` for a computer that has none. An icon that is missing or comes out empty ends the build. The renders are not committed,
but for icon.png: it says in itself which icon.svg it was drawn from, and app_meta_check.py refuses one of an older drawing.
"""
import hashlib
import math
import os
import pathlib
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import app_meta  # noqa: E402  (the one reader of app.toml)

ROOT = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))

# slug, sidebar color
APPS = [
    ("workspace", "#396A4E"),
    ("docs", "#27468F"),
    ("sheets", "#2D6A3F"),
    ("present", "#A0462A"),
    ("mail", "#1E5E7C"),
    ("drive", "#5B6A2C"),
    ("meet", "#6A3D78"),
    ("chat", "#2F7A78"),
    ("calendar", "#8E2F3A"),
    ("notes", "#8F7020"),
    ("tasks", "#4A5F8A"),
    ("contacts", "#7C3F5A"),
    ("passwords", "#3A3A42"),
    ("code", "#23395B"),
    ("forge", "#5A3A22"),
    ("review", "#8A2F2F"),
    ("companion", "#A44A3A"),
    ("builder", "#4D4A6E"),
    ("widgets", "#2F4A85"),
    ("music", "#7A2E55"),
    ("photo", "#6B4E2E"),
    ("videocut", "#3B2F5A"),
    ("paint", "#9B3D22"),
    ("reader", "#5C4A33"),
    ("pdf", "#8E2420"),
    ("setup", "#3F6A5A"),
    ("dashboard", "#2E5E5A"),
    ("monitor", "#375A3A"),
    ("clock", "#1F4E5F"),
    ("calculator", "#4B4F55"),
    ("maps", "#3E7352"),
    ("news", "#A65A1F"),
    ("player", "#463A78"),
    ("term", "#2B3038"),
    ("erp", "#4A5A3A"),
    ("selftest", "#2C6878"),
]


# ---------------------------------------------------------------- color
def _rgb(h):
    h = h.lstrip("#")
    return [int(h[i:i + 2], 16) for i in (0, 2, 4)]


def _hex(c):
    return "#%02x%02x%02x" % tuple(max(0, min(255, round(v))) for v in c)


def mix(a, b, t):
    A, B = _rgb(a), _rgb(b)
    return _hex([A[i] + (B[i] - A[i]) * t for i in range(3)])


def light(c, t):
    return mix(c, "#ffffff", t)


def dark(c, t):
    return mix(c, "#000000", t)


# ---------------------------------------------------------------- context
class Ctx:
    def __init__(self):
        self.defs = []
        self.n = 0

    def _id(self, p):
        self.n += 1
        return f"{p}{self.n}"

    @staticmethod
    def _stops(stops):
        out = []
        for s in stops:
            o, c = s[0], s[1]
            op = s[2] if len(s) > 2 else 1
            out.append(f'<stop offset="{o}" stop-color="{c}"' + (f' stop-opacity="{op}"' if op != 1 else "") + "/>")
        return "".join(out)

    def lin(self, stops, x1=0, y1=0, x2=0, y2=1, user=False, extra=""):
        i = self._id("l")
        u = ' gradientUnits="userSpaceOnUse"' if user else ""
        self.defs.append(f'<linearGradient id="{i}" x1="{x1}" y1="{y1}" x2="{x2}" y2="{y2}"{u}{extra}>{self._stops(stops)}</linearGradient>')
        return f"url(#{i})"

    def rad(self, stops, cx=.5, cy=.5, r=.5, fx=None, fy=None, user=False, extra=""):
        i = self._id("r")
        u = ' gradientUnits="userSpaceOnUse"' if user else ""
        f = (f' fx="{fx}"' if fx is not None else "") + (f' fy="{fy}"' if fy is not None else "")
        self.defs.append(f'<radialGradient id="{i}" cx="{cx}" cy="{cy}" r="{r}"{f}{u}{extra}>{self._stops(stops)}</radialGradient>')
        return f"url(#{i})"

    def clip(self, inner):
        i = self._id("c")
        self.defs.append(f'<clipPath id="{i}">{inner}</clipPath>')
        return f"url(#{i})"

    def raw(self, s):
        self.defs.append(s)


def rr(x, y, w, h, r, fill, extra=""):
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{fill}" {extra}/>'


def circ(cx, cy, r, fill, extra=""):
    return f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="{fill}" {extra}/>'


def P(d, fill, extra=""):
    return f'<path d="{d}" fill="{fill}" {extra}/>'


def polar(cx, cy, r, deg):
    a = math.radians(deg)
    return cx + r * math.cos(a), cy + r * math.sin(a)


def f1(v):
    return f"{v:.1f}"


def gloss_band(C, x, y, w, h, r, op=.55):
    """The soft top highlight every Yosemite object carries."""
    g = C.lin([(0, "#fff", op), (1, "#fff", 0)])
    return rr(x, y, w, h, r, g)


# ---------------------------------------------------------------- tile
def squircle(cx=512, cy=512, half=412, c=300, n=4.2, steps=48):
    """Square body with continuous (superellipse) corners, Apple-like: straight
    sides, corner region c wide, about a 185 px corner radius on the 824 body."""
    x0, y0, x1, y1 = cx - half, cy - half, cx + half, cy + half
    pts = []
    corners = ((x1 - c, y1 - c, 0), (x0 + c, y1 - c, 90), (x0 + c, y0 + c, 180), (x1 - c, y0 + c, 270))
    for ccx, ccy, a0 in corners:
        for i in range(steps + 1):
            t = math.radians(a0 + 90 * i / steps)
            co, si = math.cos(t), math.sin(t)
            x = ccx + c * math.copysign(abs(co) ** (2 / n), co)
            y = ccy + c * math.copysign(abs(si) ** (2 / n), si)
            pts.append(f"{x:.1f} {y:.1f}")
    return "M" + " L".join(pts) + "Z"


SQ = squircle()


def tile(C, color):
    top, bot = light(color, .30), dark(color, .34)
    g = C.lin([(0, top), (.55, color), (1, bot)])
    hi = C.rad([(0, "#fff", .30), (.6, "#fff", .06), (1, "#fff", 0)], cx=.5, cy=0, r=.85)
    vig = C.rad([(.6, "#000", 0), (1, "#000", .22)], cx=.5, cy=.45, r=.75)
    rim = C.lin([(0, "#fff", .55), (.18, "#fff", .08), (.8, "#000", 0), (1, "#000", .35)])
    cl = C.clip(f'<path d="{SQ}"/>')
    # faint stamped diagonal weave: two hatch layers, nearly invisible, gives "material"
    hatch = []
    for k in range(-1024, 1024, 22):
        hatch.append(f"M{k} 0 L{k + 1024} 1024")
    weave = f'<path d="{" ".join(hatch)}" stroke="#fff" stroke-opacity=".035" stroke-width="7" fill="none"/>'
    return (f'<path d="{SQ}" fill="#000" filter="url(#tsh)" opacity=".9"/>'
            f'<g clip-path="{cl}">'
            f'<path d="{SQ}" fill="{g}"/>{weave}'
            f'<path d="{SQ}" fill="{vig}"/>'
            f'<path d="{SQ}" fill="{hi}"/>'
            f'<path d="{SQ}" fill="none" stroke="{rim}" stroke-width="10"/>'
            f'</g>'
            f'<path d="{SQ}" fill="none" stroke="#000" stroke-opacity=".28" stroke-width="2"/>')


FILTERS = (
    '<filter id="tsh" x="-20%" y="-20%" width="140%" height="145%">'
    '<feGaussianBlur stdDeviation="14"/><feOffset dy="14"/><feComponentTransfer><feFuncA type="linear" slope=".42"/></feComponentTransfer></filter>'
    '<filter id="osh" x="-25%" y="-25%" width="150%" height="160%">'
    '<feGaussianBlur in="SourceAlpha" stdDeviation="12" result="b1"/><feOffset in="b1" dy="16" result="o1"/>'
    '<feComponentTransfer in="o1" result="s1"><feFuncA type="linear" slope=".45"/></feComponentTransfer>'
    '<feGaussianBlur in="SourceAlpha" stdDeviation="2.5" result="b2"/><feOffset in="b2" dy="4" result="o2"/>'
    '<feComponentTransfer in="o2" result="s2"><feFuncA type="linear" slope=".45"/></feComponentTransfer>'
    '<feMerge><feMergeNode in="s1"/><feMergeNode in="s2"/><feMergeNode in="SourceGraphic"/></feMerge></filter>'
    '<filter id="ssh" x="-20%" y="-20%" width="140%" height="150%">'
    '<feGaussianBlur in="SourceAlpha" stdDeviation="5" result="b"/><feOffset in="b" dy="6" result="o"/>'
    '<feComponentTransfer in="o" result="s"><feFuncA type="linear" slope=".4"/></feComponentTransfer>'
    '<feMerge><feMergeNode in="s"/><feMergeNode in="SourceGraphic"/></feMerge></filter>'
    '<filter id="glow" x="-40%" y="-40%" width="180%" height="180%">'
    '<feGaussianBlur stdDeviation="12" result="g"/><feMerge><feMergeNode in="g"/><feMergeNode in="g"/><feMergeNode in="SourceGraphic"/></feMerge></filter>'
)


def obj(inner):
    return f'<g filter="url(#osh)">{inner}</g>'


# ---------------------------------------------------------------- shared objects
def window(C, color, x, y, w, h, bar=86):
    """Glossy app window: enamel frame in the app hue, inset white sheet."""
    frame = C.lin([(0, light(color, .45)), (.12, light(color, .12)), (.5, color), (1, dark(color, .35))])
    edge = dark(color, .55)
    s = rr(x, y, w, h, 40, frame, f'stroke="{edge}" stroke-width="3"')
    s += gloss_band(C, x + 6, y + 5, w - 12, bar * .55, 34, .6)
    # title bar seam
    s += f'<path d="M{x + 18} {y + bar} H{x + w - 18}" stroke="{dark(color, .45)}" stroke-width="3" opacity=".6"/>'
    # left: restore button, right: close button, small bevelled squares
    for bx, kind in ((x + 30, "sq"), (x + w - 30 - 50, "x")):
        by = y + (bar - 50) / 2
        bg = C.lin([(0, "#fdfdfb"), (1, "#c9c4b8")])
        s += rr(bx, by, 50, 50, 11, bg, f'stroke="{dark(color, .5)}" stroke-width="3"')
        if kind == "sq":
            s += rr(bx + 14, by + 14, 22, 22, 3, "none", f'stroke="{dark(color, .55)}" stroke-width="4.5"')
        else:
            s += f'<path d="M{bx + 15} {by + 15} L{bx + 35} {by + 35} M{bx + 35} {by + 15} L{bx + 15} {by + 35}" stroke="{dark(color, .55)}" stroke-width="5" stroke-linecap="round"/>'
    # inset sheet
    sx, sy, sw, sh = x + 24, y + bar + 4, w - 48, h - bar - 28
    sheet = C.lin([(0, "#fbfaf6"), (1, "#ece8de")])
    s += rr(sx, sy, sw, sh, 16, sheet, f'stroke="{dark(color, .4)}" stroke-width="3"')
    inner = C.lin([(0, "#000", .16), (.08, "#000", 0)])
    s += rr(sx, sy, sw, sh, 16, inner)
    return s, (sx, sy, sw, sh)


def wood(C, x, y, w, h, r, base="#a8703c", grain=7, seed=1, vertical=True):
    g = C.lin([(0, light(base, .18)), (.5, base), (1, dark(base, .28))], 0, 0, 1, 0)
    s = rr(x, y, w, h, r, g)
    cl = C.clip(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}"/>')
    lines = []
    rnd = seed
    for i in range(grain * 3):
        rnd = (rnd * 1103515245 + 12345) % 2 ** 31
        off = (rnd % 1000) / 1000
        if vertical:
            gx = x + w * (i + .5) / (grain * 3)
            amp = 4 + 10 * off
            lines.append(f"M{gx:.1f} {y} C{gx + amp:.1f} {y + h * .3:.1f} {gx - amp:.1f} {y + h * .6:.1f} {gx + amp * .5:.1f} {y + h}")
        else:
            gy = y + h * (i + .5) / (grain * 3)
            amp = 3 + 8 * off
            lines.append(f"M{x} {gy:.1f} C{x + w * .3:.1f} {gy + amp:.1f} {x + w * .6:.1f} {gy - amp:.1f} {x + w} {gy + amp * .4:.1f}")
    s += f'<g clip-path="{cl}"><path d="{" ".join(lines)}" fill="none" stroke="{dark(base, .45)}" stroke-opacity=".35" stroke-width="2.2"/>'
    s += gloss_band(C, x, y, w, h * .25, r, .22) + "</g>"
    return s


def brass(C, horiz=False):
    if horiz:
        return C.lin([(0, "#8a5c12"), (.25, "#f9e19a"), (.5, "#c99a35"), (.75, "#ffe9a8"), (1, "#7d5310")], 0, 0, 1, 0)
    return C.lin([(0, "#fff0b8"), (.35, "#e0b450"), (.65, "#a8761c"), (1, "#f0cf78")])


def chrome(C, horiz=True):
    st = [(0, "#6e747c"), (.2, "#f4f6f8"), (.45, "#a9b0b8"), (.7, "#eef1f4"), (1, "#5f656d")]
    return C.lin(st, 0, 0, 1, 0) if horiz else C.lin(st)


def lens(C, cx, cy, r):
    s = circ(cx, cy, r, brass(C), 'stroke="#5a3d0c" stroke-width="4"')
    ticks = []
    for i in range(72):
        a = i * 5
        x1, y1 = polar(cx, cy, r - 4, a)
        x2, y2 = polar(cx, cy, r - 16, a)
        ticks.append(f"M{f1(x1)} {f1(y1)} L{f1(x2)} {f1(y2)}")
    s += f'<path d="{" ".join(ticks)}" stroke="#6b4a10" stroke-opacity=".55" stroke-width="3"/>'
    s += circ(cx, cy, r * .80, C.lin([(0, "#3b2a10"), (1, "#c79a3c")]), 'stroke="#f6d98a" stroke-width="3"')
    s += circ(cx, cy, r * .70, "#0b0b10")
    glass = C.rad([(0, "#2b3a66"), (.45, "#121a33"), (.8, "#07080d"), (1, "#1a1f2e")], cx=.42, cy=.38, r=.65)
    s += circ(cx, cy, r * .62, glass)
    # coating reflections: violet and green arcs
    s += f'<path d="M{f1(cx - r * .48)} {f1(cy + r * .05)} A{f1(r * .5)} {f1(r * .5)} 0 0 1 {f1(cx + r * .1)} {f1(cy - r * .47)}" stroke="#8c6cff" stroke-opacity=".55" stroke-width="{f1(r * .06)}" fill="none" stroke-linecap="round"/>'
    s += f'<path d="M{f1(cx + r * .45)} {f1(cy + r * .1)} A{f1(r * .48)} {f1(r * .48)} 0 0 1 {f1(cx + r * .05)} {f1(cy + r * .47)}" stroke="#46d6a0" stroke-opacity=".45" stroke-width="{f1(r * .05)}" fill="none" stroke-linecap="round"/>'
    s += circ(cx, cy, r * .24, C.rad([(0, "#1a2a55"), (1, "#05060a")]))
    s += f'<ellipse cx="{f1(cx - r * .2)}" cy="{f1(cy - r * .24)}" rx="{f1(r * .2)}" ry="{f1(r * .12)}" fill="#fff" opacity=".85" transform="rotate(-35 {f1(cx - r * .2)} {f1(cy - r * .24)})"/>'
    s += circ(cx + r * .24, cy + r * .22, r * .05, "#fff", 'opacity=".6"')
    return s


def camera(C, bubble=True):
    """Wooden field camera (Meet and Photo share it)."""
    s = ""
    # back frame
    s += wood(C, 232, 262, 560, 500, 34, "#5a3618", 6, 3)
    s += rr(232, 262, 560, 500, 34, "none", 'stroke="#2a1708" stroke-width="4"')
    # bellows: dark leather frames stepping inward
    for i, (inset, col) in enumerate(((30, "#2b1a10"), (52, "#3c2416"), (74, "#2a180d"), (96, "#3a2214"))):
        s += rr(232 + inset, 262 + inset * .7, 560 - inset * 2, 500 - inset * .7, 24, col, 'stroke="#140a04" stroke-width="2"')
        s += f'<path d="M{232 + inset + 14} {262 + inset * .7 + 4} H{792 - inset - 14}" stroke="#a2714a" stroke-opacity=".35" stroke-width="3"/>'
    # top knob
    s += rr(640, 236, 70, 30, 8, chrome(C), 'stroke="#3a3a3a" stroke-width="2"')
    # lens board
    s += wood(C, 318, 352, 388, 400, 22, "#b5793f", 7, 11)
    s += rr(318, 352, 388, 400, 22, "none", 'stroke="#4a2a10" stroke-width="4"')
    # corner screws
    for sx, sy in ((344, 378), (680, 378), (344, 726), (680, 726)):
        s += circ(sx, sy, 10, brass(C), 'stroke="#5a3d0c" stroke-width="2"')
        s += f'<path d="M{sx - 6} {sy} H{sx + 6}" stroke="#5a3d0c" stroke-width="2.5"/>'
    # base rail
    s += rr(280, 752, 470, 34, 10, C.lin([(0, "#c48a4e"), (1, "#6e4220")]), 'stroke="#3a200c" stroke-width="3"')
    s += lens(C, 512, 552, 158)
    if bubble:
        bub = C.lin([(0, "#fffdf3"), (1, "#e8dcb8")])
        s += f'<g filter="url(#ssh)"><path d="M690 642 H846 Q868 642 868 664 V744 Q868 766 846 766 H748 L716 806 L720 766 H690 Q668 766 668 744 V664 Q668 642 690 642 Z" fill="{bub}" stroke="#3a2a12" stroke-width="4"/>'
        s += '<path d="M700 682 H836 M700 706 H820 M700 730 H800" stroke="#3a2a12" stroke-width="7" stroke-linecap="round"/></g>'
    return s


# ---------------------------------------------------------------- the apps
def a_calendar(C, col):
    s = ""
    # page stack below
    for i, yy in enumerate((800, 788, 776)):
        s += rr(240 + i * 2, yy - 30, 544 - i * 4, 34, 18, "#d9d3c4" if i % 2 else "#efe9dc", 'stroke="#8f8676" stroke-width="2"')
    paper = C.lin([(0, "#ffffff"), (1, "#ebe7dd")])
    s += rr(232, 330, 560, 440, 38, paper, 'stroke="#8d8577" stroke-width="3"')
    # header: red leather with stitching
    red = C.lin([(0, "#f2736a"), (.15, "#e3443c"), (.7, "#b8222a"), (1, "#8c151d")])
    s += P("M232 400 V300 Q232 258 274 258 H750 Q792 258 792 300 V400 Z", red, 'stroke="#5e0d12" stroke-width="3"')
    s += gloss_band(C, 240, 262, 544, 50, 30, .5)
    s += P("M250 384 V304 Q250 276 278 276 H746 Q774 276 774 304 V384", "none", 'stroke="#fff" stroke-opacity=".55" stroke-width="3" stroke-dasharray="12 9"')
    s += rr(232, 398, 560, 12, 0, C.lin([(0, "#000", .25), (1, "#000", 0)]))
    # binder rings and holes
    for rx in (352, 672):
        s += f'<ellipse cx="{rx}" cy="300" rx="22" ry="12" fill="#3a0508"/>'
        s += rr(rx - 15, 222, 30, 86, 15, chrome(C), 'stroke="#3d4248" stroke-width="2.5"')
    # day grid, weekend columns tinted, today circled
    cw, ch, gx, gy = 54, 42, 13, 14
    x0 = 512 - (7 * cw + 6 * gx) / 2
    for c in range(7):
        x = x0 + c * (cw + gx)
        s += rr(x + 8, 438, cw - 16, 10, 5, "#c6362f" if c >= 5 else "#7d756a")
    for r in range(5):
        for c in range(7):
            if r == 0 and c < 2:
                continue
            if r == 4 and c > 3:
                continue
            x, y = x0 + c * (cw + gx), 470 + r * (ch + gy)
            fill = "#f3d6d3" if c >= 5 else "#e2ddd2"
            s += rr(x, y, cw, ch, 9, fill)
            s += rr(x + 3, y + ch - 6, cw - 6, 4, 2, "#000", 'opacity=".06"')
    tx, ty = x0 + 3 * (cw + gx) + cw / 2, 470 + 2 * (ch + gy) + ch / 2
    s += f'<circle cx="{tx}" cy="{ty}" r="38" fill="{C.rad([(0, "#ff6a5e"), (1, "#c8231f")])}" stroke="#7d0f12" stroke-width="3"/>'
    s += f'<ellipse cx="{tx}" cy="{ty - 14}" rx="24" ry="12" fill="#fff" opacity=".45"/>'
    return obj(s)


def eye(C, cx, cy, w, h):
    ex1, ex2 = cx - w / 2, cx + w / 2
    almond = f"M{ex1} {cy} Q{cx} {cy - h} {ex2} {cy} Q{cx} {cy + h * .95} {ex1} {cy} Z"
    cl = C.clip(f'<path d="{almond}"/>')
    scl = C.rad([(0, "#ffffff"), (.6, "#f4efe8"), (1, "#cdbfb0")], r=.6)
    s = P(almond, scl)
    s += f'<g clip-path="{cl}">'
    ir = h * .46
    iris = C.rad([(0, "#2a1608"), (.32, "#6e3f18"), (.62, "#b97a38"), (.86, "#8a5524"), (1, "#3a1f0c")])
    s += circ(cx, cy + 4, ir, iris)
    fib = []
    for i in range(64):
        a = i * 360 / 64
        x1, y1 = polar(cx, cy + 4, ir * .42, a)
        x2, y2 = polar(cx, cy + 4, ir * (.86 if i % 2 else .96), a + 4)
        fib.append(f"M{f1(x1)} {f1(y1)} L{f1(x2)} {f1(y2)}")
    s += f'<path d="{" ".join(fib)}" stroke="#2a1306" stroke-opacity=".4" stroke-width="2.4"/>'
    s += f'<path d="{" ".join(fib[::3])}" stroke="#f2c27a" stroke-opacity=".35" stroke-width="1.6"/>'
    s += circ(cx, cy + 4, ir, "none", 'stroke="#1c0d04" stroke-width="7"')
    s += circ(cx, cy + 4, ir * .40, "#070504")
    # lid shadow on the eyeball
    s += P(f"M{ex1} {cy} Q{cx} {cy - h} {ex2} {cy} L{ex2} {cy - h} L{ex1} {cy - h} Z", "none")
    s += rr(ex1, cy - h, w, h * .78, 0, C.lin([(0, "#3a2418", .55), (1, "#3a2418", 0)]))
    s += f'<ellipse cx="{cx - ir * .35}" cy="{cy - ir * .3}" rx="{ir * .2}" ry="{ir * .16}" fill="#fff" opacity=".95"/>'
    s += circ(cx + ir * .35, cy + ir * .38, ir * .07, "#fff", 'opacity=".7"')
    s += "</g>"
    # lids and lashes
    s += f'<path d="M{ex1 - 8} {cy + 2} Q{cx} {cy - h - 4} {ex2 + 6} {cy - 6}" stroke="#1d1410" stroke-width="15" fill="none" stroke-linecap="round"/>'
    s += f'<path d="M{ex1 + 10} {cy + 6} Q{cx} {cy + h * .98} {ex2 - 6} {cy + 2}" stroke="#4a3328" stroke-width="6" fill="none" stroke-linecap="round"/>'
    s += f'<path d="M{ex1 + 20} {cy - h * .55} Q{cx} {cy - h * 1.38} {ex2 - 10} {cy - h * .55}" stroke="#8a6a58" stroke-opacity=".5" stroke-width="5" fill="none"/>'
    lashes = []
    for i in range(11):
        t = .18 + i * .07
        # point on upper lid quadratic
        bx = (1 - t) ** 2 * ex1 + 2 * (1 - t) * t * cx + t * t * ex2
        by = (1 - t) ** 2 * cy + 2 * (1 - t) * t * (cy - h) + t * t * cy
        ang = -90 + (t - .5) * 120
        lx, ly = polar(bx, by, 34 + 10 * math.sin(t * math.pi), ang)
        lashes.append(f"M{f1(bx)} {f1(by)} Q{f1((bx + lx) / 2 + 8)} {f1((by + ly) / 2)} {f1(lx + 6)} {f1(ly)}")
    s += f'<path d="{" ".join(lashes)}" stroke="#1d1410" stroke-width="5" fill="none" stroke-linecap="round"/>'
    return s


def a_present(C, col):
    s, (sx, sy, sw, sh) = window(C, "#e0702c", 188, 250, 648, 540)
    # stage light on the slide
    s += rr(sx, sy, sw, sh, 16, C.rad([(0, "#fff7e6"), (1, "#fff7e6", 0)], cy=.4, r=.6))
    s += eye(C, 512, sy + sh / 2 + 6, 500, 228)
    return obj(s)


def a_docs(C, col):
    s, (sx, sy, sw, sh) = window(C, "#3e6fd0", 188, 250, 648, 540)
    for i in range(5):
        y = sy + 70 + i * 70
        s += f'<path d="M{sx + 30} {y} H{sx + sw - 30}" stroke="#8fb0e8" stroke-opacity=".35" stroke-width="2"/>'
    ink = C.lin([(0, "#2b4f9e"), (1, "#14275a")])
    A = ("M416 402 L446 402 L556 684 L580 690 L580 704 L482 704 L482 690 L506 684 L480 612 L370 612 "
         "L344 684 L366 690 L366 704 L296 704 L296 690 L318 684 Z M382 580 L470 580 L428 462 Z")
    g = f'<g transform="translate(-34 8)">'
    g += P(A, ink, 'fill-rule="evenodd"')
    g += f'<ellipse cx="642" cy="636" rx="52" ry="58" fill="none" stroke="{ink}" stroke-width="30"/>'
    g += f'<path d="M701 568 V676 Q701 700 726 700" fill="none" stroke="{ink}" stroke-width="32" stroke-linecap="round"/>'
    # text cursor (I-beam)
    g += '<path d="M786 498 V708 M762 494 Q786 494 786 510 Q786 494 810 494 M762 712 Q786 712 786 696 Q786 712 810 712" stroke="#2f7bff" stroke-width="11" fill="none" stroke-linecap="round"/>'
    g += "</g>"
    s += g
    return obj(s)


def a_sheets(C, col):
    s, (sx, sy, sw, sh) = window(C, "#3fa45a", 188, 250, 648, 540)
    x0, y0, W, H = 246, 380, 532, 338
    colw = [62, 117, 117, 118, 118]
    rowh = [58, 70, 70, 70, 70]
    xs = [x0]
    for w in colw:
        xs.append(xs[-1] + w)
    ys = [y0]
    for h in rowh:
        ys.append(ys[-1] + h)
    s += rr(x0, y0, W, H, 8, "#ffffff")
    hdr = C.lin([(0, "#e2f1e2"), (1, "#bcdcbc")])
    s += rr(x0, y0, W, rowh[0], 0, hdr) + rr(x0, y0, colw[0], H, 0, hdr)
    s += rr(xs[0], ys[0], colw[0], rowh[0], 0, C.lin([(0, "#5bb86e"), (1, "#2f7f43")]))
    bright = C.lin([(0, "#8fe07a"), (1, "#4cbf45")])
    s += rr(xs[1], ys[1], colw[1], rowh[1], 0, bright)
    s += rr(xs[2], ys[4], colw[2] + colw[3], rowh[4], 0, bright)
    s += rr(xs[1], ys[3], colw[1], rowh[3], 0, "#dff3d9")
    grid = " ".join(f"M{x} {y0} V{y0 + H}" for x in xs[1:-1]) + " " + " ".join(f"M{x0} {y} H{x0 + W}" for y in ys[1:-1])
    s += f'<path d="{grid}" stroke="#2d6a3f" stroke-width="3"/>'
    # bar chart card in the right block
    s += rr(xs[3] + 14, ys[1] + 12, colw[3] + colw[4] - 28, rowh[1] + rowh[2] + rowh[3] - 24, 10, "#ffffff", 'stroke="#2d6a3f" stroke-width="3" filter="url(#ssh)"')
    base = ys[4] - 24
    for i, (hh, c) in enumerate(((60, "#59c25a"), (100, "#3aa648"), (150, "#2b8a3a"))):
        bx = xs[3] + 44 + i * 58
        s += rr(bx, base - hh, 38, hh, 5, C.lin([(0, light(c, .35)), (1, dark(c, .2))], 0, 0, 1, 0))
        s += rr(bx + 4, base - hh + 3, 10, hh - 6, 4, "#fff", 'opacity=".35"')
    s += f'<path d="M{xs[3] + 34} {base} H{xs[5] - 34}" stroke="#1d4a2a" stroke-width="4"/>'
    # Sigma in the corner cell
    cx, cy = (xs[4] + xs[5]) / 2, (ys[4] + ys[5]) / 2
    s += f'<path d="M{cx + 18} {cy - 22} H{cx - 18} L{cx + 4} {cy} L{cx - 18} {cy + 22} H{cx + 18}" stroke="#1d4a2a" stroke-width="7" fill="none" stroke-linejoin="round" stroke-linecap="round"/>'
    s += rr(x0, y0, W, H, 8, "none", 'stroke="#1d4a2a" stroke-width="5"')
    # text strokes in cells
    for r in (2, 3):
        for c in (2,):
            s += f'<path d="M{xs[c] + 18} {ys[r] + 36} H{xs[c] + 90}" stroke="#3b4a3e" stroke-width="7" stroke-linecap="round" opacity=".55"/>'
    return obj(s)


def a_mail(C, col):
    s = ""
    x, y, w, h = 186, 300, 652, 440
    pat = C._id("p")
    C.raw(f'<pattern id="{pat}" width="88" height="88" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">'
          f'<rect width="88" height="88" fill="#fbf8f0"/><rect width="22" height="88" fill="#d9342b"/><rect x="44" width="22" height="88" fill="#2f74c0"/></pattern>')
    cl = C.clip(f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="26"/>')
    paper = C.lin([(0, "#fffdf7"), (1, "#ece4d2")])
    s += rr(x, y, w, h, 26, f"url(#{pat})")
    s += f'<g clip-path="{cl}">'
    b = 30
    ix, iy, iw, ih = x + b, y + b, w - 2 * b, h - 2 * b
    s += rr(ix, iy, iw, ih, 6, paper)
    cx, cy = 512, 560
    # side and bottom flaps
    s += P(f"M{ix} {iy + ih} L{cx} {cy - 10} L{ix + iw} {iy + ih} Z", C.lin([(0, "#e6dcc6"), (1, "#fbf6ea")]), 'stroke="#b9ab8e" stroke-width="3"')
    s += P(f"M{ix} {iy} L{cx - 40} {cy} L{ix} {iy + ih} Z", C.lin([(0, "#f6efdf"), (1, "#e2d6bc")], 0, 0, 1, 0), 'stroke="#c4b598" stroke-width="2"')
    s += P(f"M{ix + iw} {iy} L{cx + 40} {cy} L{ix + iw} {iy + ih} Z", C.lin([(0, "#e2d6bc"), (1, "#f6efdf")], 0, 0, 1, 0), 'stroke="#c4b598" stroke-width="2"')
    # top flap (closed, casting a shadow)
    s += P(f"M{ix - 4} {iy - 2} L{cx} {cy + 22} L{ix + iw + 4} {iy - 2} Z", "#000", 'opacity=".12"')
    s += P(f"M{ix - 4} {iy - 4} L{cx} {cy} L{ix + iw + 4} {iy - 4} Z", C.lin([(0, "#ffffff"), (1, "#efe6d2")]), 'stroke="#b3a280" stroke-width="3" stroke-linejoin="round"')
    s += "</g>"
    s += rr(x, y, w, h, 26, "none", 'stroke="#2a3340" stroke-width="4"')
    # stamp with perforation
    stx, sty = 640, 338
    s += f'<g filter="url(#ssh)" transform="rotate(4 {stx + 55} {sty + 62})">'
    s += rr(stx, sty, 110, 124, 4, "#fffdf8", 'stroke="#fffdf8" stroke-width="10" stroke-dasharray="1 9" stroke-linecap="round"')
    s += rr(stx + 12, sty + 12, 86, 100, 3, C.lin([(0, "#e8473d"), (1, "#a81f22")]))
    s += P(f"M{stx + 22} {sty + 66} L{stx + 52} {sty + 60} L{stx + 70} {sty + 34} L{stx + 80} {sty + 36} L{stx + 72} {sty + 60} L{stx + 90} {sty + 58} L{stx + 94} {sty + 50} L{stx + 100} {sty + 51} L{stx + 98} {sty + 66} L{stx + 100} {sty + 80} L{stx + 94} {sty + 81} L{stx + 90} {sty + 73} L{stx + 72} {sty + 72} L{stx + 80} {sty + 96} L{stx + 70} {sty + 98} L{stx + 52} {sty + 72} L{stx + 22} {sty + 68} Z", "#fff")
    s += "</g>"
    # wax seal
    seal = C.rad([(0, "#ff6a5c"), (.55, "#d3261f"), (1, "#7e0e0e")], cx=.42, cy=.38, r=.62)
    blob = []
    for i in range(24):
        a = i * 15
        rr_ = 74 + (7 if i % 3 == 0 else 0) + (4 if i % 5 == 0 else 0)
        px, py = polar(cx, cy, rr_, a)
        blob.append(f"{f1(px)} {f1(py)}")
    s += f'<g filter="url(#ssh)"><path d="M{" L".join(blob)} Z" fill="{seal}" stroke="#6a0a0a" stroke-width="3" stroke-linejoin="round"/>'
    s += circ(cx, cy, 50, "none", 'stroke="#7e0e0e" stroke-width="6" opacity=".7"')
    s += circ(cx, cy, 50, "none", 'stroke="#ff9a8a" stroke-width="2" opacity=".6" transform="translate(-1 -2)"')
    star = []
    for i in range(10):
        r_ = 36 if i % 2 == 0 else 15
        px, py = polar(cx, cy + 2, r_, -90 + i * 36)
        star.append(f"{f1(px)} {f1(py)}")
    s += f'<path d="M{" L".join(star)} Z" fill="#fff5ef" stroke="#8a1010" stroke-width="2"/>'
    s += f'<ellipse cx="{cx - 26}" cy="{cy - 34}" rx="22" ry="10" fill="#fff" opacity=".4" transform="rotate(-30 {cx - 26} {cy - 34})"/></g>'
    return obj(s)


def a_drive(C, col):
    s = ""
    back = C.lin([(0, "#e0874c"), (1, "#9c4624")])
    s += P("M226 330 Q226 296 260 296 H400 Q420 296 432 312 L452 336 H764 Q794 336 794 366 V752 Q794 782 764 782 H256 Q226 782 226 752 Z", back, 'stroke="#5e2a12" stroke-width="4"')
    s += gloss_band(C, 236, 300, 180, 26, 12, .35)
    # paper going in, with a second sheet behind
    s += '<g transform="rotate(9 560 420)">'
    s += rr(424, 236, 300, 380, 10, "#efece4", 'stroke="#7c7466" stroke-width="3"')
    s += "</g>"
    s += '<g transform="rotate(-6 540 400)" filter="url(#ssh)">'
    s += rr(396, 214, 300, 380, 10, C.lin([(0, "#ffffff"), (1, "#eeebe3")]), 'stroke="#6f6758" stroke-width="3"')
    for i in range(6):
        s += f'<path d="M{430} {270 + i * 40} H{(650 if i % 3 else 600)}" stroke="#9aa6b8" stroke-width="8" stroke-linecap="round"/>'
    s += "</g>"
    front = C.lin([(0, "#ffe07a"), (.35, "#f8c440"), (1, "#d98f14")])
    s += P("M238 442 Q240 418 266 416 L780 404 Q808 404 806 432 L790 754 Q788 782 760 782 H264 Q236 782 236 754 Z", front, 'stroke="#8a5a0c" stroke-width="4"')
    s += P("M252 436 Q254 428 268 428 L778 416 Q792 416 792 430 L791 452 L252 466 Z", "#fff", 'opacity=".45"')
    s += '<path d="M262 740 L776 730" stroke="#a56a0a" stroke-opacity=".4" stroke-width="3"/>'
    s += '<path d="M262 476 L786 464" stroke="#fff" stroke-opacity=".3" stroke-width="3"/>'
    # folder label slot
    s += rr(436, 560, 156, 64, 10, C.lin([(0, "#fffaf0"), (1, "#efe2c0")]), 'stroke="#a56a0a" stroke-width="3"')
    s += '<path d="M456 584 H572 M456 602 H540" stroke="#a56a0a" stroke-width="6" stroke-linecap="round" opacity=".7"/>'
    return obj(s)


def a_meet(C, col):
    return obj(camera(C, True))


def a_photo(C, col):
    s = f'<g transform="translate(120 70) scale(.82)">{camera(C, False)}</g>'
    # flash: reflector dish, bulb, holder
    s += f'<g transform="translate(40 40) scale(.94)">'
    s += rr(258, 470, 40, 210, 14, C.lin([(0, "#a8703c"), (.5, "#7a4a22"), (1, "#4a2a10")], 0, 0, 1, 0), 'stroke="#3a1e08" stroke-width="3"')
    for yy in (480, 640):
        s += rr(252, yy, 52, 18, 6, brass(C, True), 'stroke="#5a3d0c" stroke-width="2"')
    s += rr(300, 548, 96, 24, 8, brass(C, True), 'stroke="#5a3d0c" stroke-width="2"')
    s += circ(312, 600, 12, brass(C), 'stroke="#5a3d0c" stroke-width="2"')
    dish = C.rad([(0, "#fff6d0"), (.35, "#f0c860"), (.75, "#b98424"), (1, "#7a5210")], fx=.45, fy=.42)
    s += circ(278, 322, 160, dish, 'stroke="#5a3d0c" stroke-width="5"')
    rays = []
    for i in range(36):
        x1, y1 = polar(278, 322, 40, i * 10)
        x2, y2 = polar(278, 322, 152, i * 10)
        rays.append(f"M{f1(x1)} {f1(y1)} L{f1(x2)} {f1(y2)}")
    s += f'<path d="{" ".join(rays)}" stroke="#7a5210" stroke-opacity=".35" stroke-width="2.5"/>'
    for r_ in (70, 110, 140):
        s += circ(278, 322, r_, "none", 'stroke="#fff3c0" stroke-opacity=".45" stroke-width="2"')
    s += rr(262, 380, 32, 96, 6, brass(C, True), 'stroke="#5a3d0c" stroke-width="2"')
    bulb = C.rad([(0, "#ffffff", .95), (.6, "#fff8dc", .75), (1, "#d8cfa8", .8)], cx=.4, cy=.35)
    s += P("M278 236 C324 236 330 300 306 334 Q296 350 296 382 H260 Q260 350 250 334 C226 300 232 236 278 236 Z", bulb, 'stroke="#8a7a50" stroke-width="3"')
    s += '<path d="M266 382 L266 330 Q270 300 278 318 Q286 300 290 330 L290 382" stroke="#b87a1c" stroke-width="3" fill="none"/>'
    s += '<path d="M262 300 Q278 288 294 300" stroke="#ff9a2a" stroke-width="4" fill="none"/>'
    s += '<ellipse cx="262" cy="268" rx="9" ry="20" fill="#fff" opacity=".9" transform="rotate(20 262 268)"/>'
    s += "</g>"
    return obj(s)


def a_chat(C, col):
    s = ""
    green = C.lin([(0, "#8ef08e"), (.45, "#3cc45a"), (1, "#1d8a3c")])
    s += P("M470 244 H754 Q826 244 826 316 V560 Q826 632 754 632 H738 L760 724 L668 632 H470 Q398 632 398 560 V316 Q398 244 470 244 Z", green, 'stroke="#0f5a26" stroke-width="5" stroke-linejoin="round"')
    s += P("M478 260 H746 Q808 260 808 318 V360 Q620 400 416 370 V318 Q416 260 478 260 Z", C.lin([(0, "#fff", .55), (1, "#fff", 0)]))
    # front bubble with shadow onto the green
    wht = C.lin([(0, "#ffffff"), (1, "#dfe3e8")])
    s += '<g filter="url(#ssh)">'
    s += P("M266 372 H544 Q610 372 610 438 V632 Q610 698 544 698 H332 L250 790 L268 698 Q200 698 200 632 V438 Q200 372 266 372 Z", wht, 'stroke="#3a4048" stroke-width="5" stroke-linejoin="round"')
    s += "</g>"
    s += P("M270 386 H540 Q594 386 594 440 V464 Q400 494 216 466 V440 Q216 386 270 386 Z", C.lin([(0, "#fff", .9), (1, "#fff", 0)]))
    for i, c in enumerate(("#9aa3ad", "#7d8792", "#5f6974")):
        dx = 318 + i * 86
        s += circ(dx, 545, 28, C.rad([(0, light(c, .4)), (1, dark(c, .2))], cy=.35))
        s += f'<ellipse cx="{dx - 8}" cy="{535}" rx="10" ry="6" fill="#fff" opacity=".6"/>'
    return obj(s)


def a_notes(C, col):
    s = ""
    paper = C.lin([(0, "#fff6cc"), (1, "#f0d98a")])
    # torn left edge
    pts = []
    for i in range(30):
        yy = 278 + i * 18.5
        xx = 262 + (8 if i % 2 else -2) + (5 if i % 5 == 0 else 0)
        pts.append(f"L{xx} {f1(yy)}")
    d = "M262 260 H746 Q770 260 770 284 V792 Q770 816 746 816 H270 " + " ".join(reversed(pts)) + " Z"
    s += P(d, paper, 'stroke="#6b5220" stroke-width="3"')
    # binding strip
    s += P("M262 236 H754 Q778 236 778 260 V300 H262 Z", C.lin([(0, "#b0442c"), (1, "#6e2212")]), 'stroke="#3e1208" stroke-width="3"')
    s += gloss_band(C, 268, 240, 504, 18, 8, .35)
    lines = " ".join(f"M276 {y} H760" for y in range(370, 800, 56))
    s += f'<path d="{lines}" stroke="#6f8fb0" stroke-opacity=".55" stroke-width="3"/>'
    s += '<path d="M330 304 V812" stroke="#d24a3c" stroke-opacity=".7" stroke-width="3"/>'
    ink = "#1d2440"
    hw = [
        "M350 356 c8 -28 14 -28 18 0 c4 -26 12 -26 16 0 c6 -20 14 -18 16 0 l6 -30 m0 30 c8 -20 18 -20 20 0 c6 -16 16 -16 20 0 c8 -18 16 -18 20 0 c6 -24 14 -24 16 0 m14 -6 c10 -12 20 -12 26 4 c8 -14 18 -14 22 0",
        "M350 412 c10 -18 18 -18 22 0 c6 -22 14 -22 18 0 c8 -14 16 -14 20 0 m16 -8 c10 -16 18 -14 22 2 c6 -18 16 -18 22 0 c8 -12 16 -12 18 2 m18 -6 c8 -16 18 -16 22 0",
        "M350 468 c10 -20 18 -20 22 0 c4 -18 14 -18 18 0 m18 -4 c8 -14 18 -14 22 0 c6 -18 14 -18 18 0",
        "M350 524 c8 -26 16 -26 18 0 c6 -18 14 -18 18 0 c8 -20 16 -20 20 0 c6 -12 12 -12 14 0",
    ]
    for d in hw:
        s += P(d, "none", f'stroke="{ink}" stroke-width="5.5" stroke-linecap="round" stroke-linejoin="round"')
    # fountain pen, nib on the end of the last line
    pen = ""
    pen += P("M0 0 L64 -22 Q80 0 64 22 Z", C.lin([(0, "#fff2b0"), (.5, "#d6a32e"), (1, "#8a6010")]), 'stroke="#5a3d0c" stroke-width="2.5"')
    pen += '<path d="M6 0 L48 0" stroke="#5a3d0c" stroke-width="2.5"/>' + circ(48, 0, 4, "#5a3d0c")
    lac = C.lin([(0, "#6a6f78"), (.25, "#1b1d22"), (.6, "#0a0b0d"), (1, "#2d3036")])
    pen += rr(60, -20, 56, 40, 10, lac)
    for rx_ in (74, 86, 98):
        pen += f'<path d="M{rx_} -19 V19" stroke="#3a3d44" stroke-width="3"/>'
    pen += rr(112, -26, 16, 52, 4, brass(C))
    pen += rr(126, -28, 220, 56, 14, lac)
    pen += rr(136, -24, 200, 10, 5, "#fff", 'opacity=".28"')
    pen += rr(340, -28, 18, 56, 4, brass(C))
    pen += P("M356 -28 H420 Q446 -28 446 0 Q446 28 420 28 H356 Z", lac)
    pen += rr(372, -40, 62, 12, 6, brass(C), 'stroke="#5a3d0c" stroke-width="1.5"')
    pen += circ(440, 0, 7, brass(C))
    s += f'<g transform="translate(470 512) rotate(-52)" filter="url(#ssh)">{pen}</g>'
    return obj(s)


def a_tasks(C, col):
    s = ""
    s += wood(C, 232, 226, 560, 600, 40, "#b8834a", 8, 5, vertical=False)
    s += rr(232, 226, 560, 600, 40, "none", 'stroke="#4a2c10" stroke-width="4"')
    paper = C.lin([(0, "#fffbee"), (1, "#f1e6c8")])
    s += P("M282 300 H742 V720 L692 770 H282 Z", paper, 'stroke="#8a7650" stroke-width="3"')
    s += P("M742 720 L692 770 V734 Q692 720 706 720 Z", C.lin([(0, "#d8cba8"), (1, "#fff7e0")]), 'stroke="#8a7650" stroke-width="3"')
    # clip
    clipg = C.lin([(0, "#f5f7f9"), (.4, "#b8bfc8"), (.6, "#e8ecf0"), (1, "#6a7078")])
    s += '<g filter="url(#ssh)">'
    s += P("M392 334 L410 266 Q414 254 428 254 H596 Q610 254 614 266 L632 334 Z", clipg, 'stroke="#3d4248" stroke-width="3.5" stroke-linejoin="round"')
    s += circ(512, 234, 38, clipg, 'stroke="#3d4248" stroke-width="3.5"')
    s += circ(512, 234, 16, "#2b1a0c", 'stroke="#3d4248" stroke-width="2"')
    s += '<path d="M420 300 H604" stroke="#fff" stroke-opacity=".7" stroke-width="3"/>'
    s += "</g>"
    for i, c in enumerate(("#e2672e", "#1f86a8", "#e2672e")):
        y = 386 + i * 120
        s += rr(318, y, 74, 74, 12, "#fffef8", 'stroke="#3a2a14" stroke-width="5"')
        s += f'<path d="M430 {y + 62} H708" stroke="#a89a7c" stroke-width="7" stroke-linecap="round"/>'
        s += f'<path d="M462 {y + 30} H650" stroke="#c9bea2" stroke-width="7" stroke-linecap="round"/>'
        chk = f"M330 {y + 34} L370 {y + 76} L452 {y - 16}"
        s += P(chk, "none", f'stroke="{dark(c, .45)}" stroke-width="30" stroke-linecap="round" stroke-linejoin="round"')
        s += P(chk, "none", f'stroke="{c}" stroke-width="21" stroke-linecap="round" stroke-linejoin="round"')
        s += P(f"M334 {y + 32} L370 {y + 70} L448 {y - 14}", "none", f'stroke="{light(c, .5)}" stroke-width="5" stroke-linecap="round" stroke-linejoin="round" opacity=".8" transform="translate(-2 -6)"')
    return obj(s)


def a_workspace(C, col):
    s = ""
    s += rr(236, 236, 552, 520, 34, C.lin([(0, "#3b4248"), (1, "#15191c")]), 'stroke="#0b0d0f" stroke-width="4"')
    for i in range(3):
        y = 262 + i * 160
        alu = C.lin([(0, "#fbfcfd"), (.5, "#d3d8de"), (1, "#a4abb3")])
        s += rr(258, y, 508, 140, 18, alu, 'stroke="#4b5158" stroke-width="3"')
        s += rr(264, y + 4, 496, 30, 14, "#fff", 'opacity=".55"')
        # vents
        for k in range(9):
            s += rr(290 + k * 24, y + 46, 12, 64, 6, C.lin([(0, "#2c3238"), (1, "#5d656d")]))
        # drive bay
        s += rr(528, y + 46, 150, 54, 9, C.lin([(0, "#8a929b"), (1, "#e4e8ec")]), 'stroke="#59606a" stroke-width="2"')
        s += f'<path d="M540 {y + 73} H664" stroke="#4b5158" stroke-width="4" stroke-linecap="round"/>'
        # LEDs
        for k, c in enumerate(("#4dff7a", "#4dff7a" if i != 1 else "#ffb02e")):
            lx = 706 + k * 30
            s += circ(lx, y + 72, 16, c, 'opacity=".35"')
            s += circ(lx, y + 72, 9, C.rad([(0, "#ffffff"), (.4, c), (1, dark(c, .45))]), 'stroke="#2c3238" stroke-width="2"')
    # feet
    for fx in (270, 700):
        s += rr(fx, 754, 54, 22, 8, "#15191c")
    # globe badge
    gx, gy, gr = 706, 676, 116
    gl = C.rad([(0, "#9cf0b6"), (.5, "#3aa66a"), (1, "#14552f")], cx=.4, cy=.35, r=.7)
    s += f'<g filter="url(#ssh)">' + circ(gx, gy, gr + 10, chrome(C, False), 'stroke="#2b3036" stroke-width="3"')
    s += circ(gx, gy, gr, gl)
    s += f'<g stroke="#eafff0" stroke-opacity=".85" stroke-width="5" fill="none">'
    s += circ(gx, gy, gr - 6, "none")
    s += f'<ellipse cx="{gx}" cy="{gy}" rx="{gr * .45}" ry="{gr - 6}"/><path d="M{gx} {gy - gr + 6} V{gy + gr - 6} M{gx - gr + 6} {gy} H{gx + gr - 6}"/>'
    s += f'<path d="M{gx - gr * .86} {gy - gr * .45} Q{gx} {gy - gr * .3} {gx + gr * .86} {gy - gr * .45} M{gx - gr * .86} {gy + gr * .45} Q{gx} {gy + gr * .3} {gx + gr * .86} {gy + gr * .45}"/></g>'
    s += f'<ellipse cx="{gx - 30}" cy="{gy - 52}" rx="58" ry="28" fill="#fff" opacity=".35" transform="rotate(-20 {gx - 30} {gy - 52})"/></g>'
    return obj(s)


def a_contacts(C, col):
    s = ""
    # page block peeking right + tabs
    s += rr(300, 240, 468, 560, 22, C.lin([(0, "#fffaf0"), (1, "#e5dac2")], 0, 0, 1, 0), 'stroke="#7a6a50" stroke-width="3"')
    for i in range(6):
        s += f'<path d="M{752 + i * 2.5} 262 V780" stroke="#b9ab8e" stroke-width="1.5"/>'
    for i, c in enumerate(("#e0453a", "#f09a2a", "#e8c43a", "#4fb05a", "#3a86d0")):
        y = 274 + i * 100
        s += P(f"M740 {y} H800 Q818 {y} 818 {y + 18} V{y + 62} Q818 {y + 80} 800 {y + 80} H740 Z", C.lin([(0, light(c, .25)), (1, dark(c, .2))], 0, 0, 1, 0), f'stroke="{dark(c, .5)}" stroke-width="3"')
        s += rr(786, y + 14, 6, 52, 3, "#fff", 'opacity=".35"')
    leather = C.lin([(0, "#b45e80"), (.5, "#8a3a5c"), (1, "#5a2038")])
    s += rr(222, 226, 530, 590, 34, leather, 'stroke="#3a1024" stroke-width="4"')
    s += rr(222, 226, 72, 590, 30, C.lin([(0, "#4a1a2e"), (1, "#7a3050")], 0, 0, 1, 0))
    for yy in (300, 420, 620, 740):
        s += f'<path d="M226 {yy} H290" stroke="#2e0a1a" stroke-width="5"/><path d="M226 {yy + 5} H290" stroke="#c97a98" stroke-opacity=".5" stroke-width="2"/>'
    s += rr(312, 248, 418, 546, 22, "none", 'stroke="#f3c6d6" stroke-opacity=".6" stroke-width="3" stroke-dasharray="12 9"')
    s += gloss_band(C, 228, 232, 518, 90, 30, .22)
    # gold medallion with a person
    cx, cy = 522, 520
    gold = brass(C)
    s += f'<ellipse cx="{cx}" cy="{cy}" rx="150" ry="180" fill="{gold}" stroke="#5a3d0c" stroke-width="4"/>'
    s += f'<ellipse cx="{cx}" cy="{cy}" rx="126" ry="156" fill="{C.lin([(0, "#6e2442"), (1, "#3e0f24")])}" stroke="#ffe7a0" stroke-width="3"/>'
    person = C.lin([(0, "#fff0b8"), (.5, "#e0b450"), (1, "#9a6a18")])
    s += circ(cx, cy - 46, 52, person)
    clp = C.clip(f'<ellipse cx="{cx}" cy="{cy}" rx="126" ry="156"/>')
    s += f'<g clip-path="{clp}">' + P(f"M{cx - 104} {cy + 156} Q{cx - 104} {cy + 26} {cx} {cy + 24} Q{cx + 104} {cy + 26} {cx + 104} {cy + 156} Z", person) + "</g>"
    s += f'<ellipse cx="{cx - 40}" cy="{cy - 110}" rx="60" ry="26" fill="#fff" opacity=".25" transform="rotate(-25 {cx - 40} {cy - 110})"/>'
    return obj(s)


def a_passwords(C, col):
    s = ""
    sh = C.lin([(0, "#5d636b"), (.18, "#f6f8fa"), (.4, "#9aa2ab"), (.6, "#eef1f4"), (.82, "#a1a8b0"), (1, "#4c5259")], 0, 0, 1, 0)
    s += P("M352 470 V352 Q352 206 512 206 Q672 206 672 352 V470 H604 V356 Q604 276 512 276 Q420 276 420 356 V470 Z", sh, 'stroke="#2c3036" stroke-width="4"')
    body = C.lin([(0, "#ffe9a0"), (.12, "#f0c860"), (.55, "#c8932f"), (1, "#7a5010")])
    s += rr(246, 444, 532, 372, 64, body, 'stroke="#4a3008" stroke-width="5"')
    s += gloss_band(C, 256, 450, 512, 80, 56, .55)
    for yy in (548, 712):
        s += f'<path d="M270 {yy} H754" stroke="#7a5010" stroke-width="4" opacity=".55"/><path d="M270 {yy + 4} H754" stroke="#fff3c0" stroke-width="2" opacity=".6"/>'
    for rx_, ry_ in ((292, 488), (732, 488), (292, 772), (732, 772)):
        s += circ(rx_, ry_, 13, C.rad([(0, "#fff6d0"), (1, "#8a5d14")], cx=.35, cy=.3), 'stroke="#4a3008" stroke-width="2"')
    # escutcheon + keyhole
    s += circ(512, 620, 88, C.rad([(0, "#a8761c"), (.8, "#e8bc58"), (1, "#7a5010")]), 'stroke="#4a3008" stroke-width="4"')
    s += circ(512, 620, 70, "none", 'stroke="#fff0b8" stroke-opacity=".5" stroke-width="3"')
    s += P("M512 560 Q546 560 546 594 Q546 614 530 624 L544 690 H480 L494 624 Q478 614 478 594 Q478 560 512 560 Z", C.lin([(0, "#000"), (1, "#2a1c06")]))
    s += P("M512 566 Q540 566 540 594", "none", 'stroke="#000" stroke-opacity=".5" stroke-width="5"')
    return obj(s)


def a_code(C, col):
    s = ""
    s += rr(196, 250, 632, 528, 44, C.lin([(0, "#3a4a66"), (.12, "#1e2a40"), (1, "#0b1220")]), 'stroke="#05080e" stroke-width="4"')
    s += rr(196, 250, 632, 74, 44, C.lin([(0, "#5a6a88"), (1, "#2a3650")]))
    s += rr(196, 300, 632, 24, 0, "#2a3650")
    s += '<path d="M200 324 H824" stroke="#05080e" stroke-width="3"/>'
    for i, c in enumerate(("#ff5f57", "#febc2e", "#28c840")):
        s += circ(244 + i * 40, 287, 14, C.rad([(0, light(c, .45)), (1, dark(c, .2))], cy=.3), f'stroke="{dark(c, .45)}" stroke-width="2"')
    rows = [
        [(250, 70, "#ff7ab6"), (330, 130, "#7ab8ff")],
        [(290, 90, "#c792ea"), (390, 170, "#ffd479"), (570, 60, "#9aa8bd")],
        [(290, 140, "#7ab8ff"), (440, 110, "#a3e66a")],
        [(330, 100, "#ffd479"), (440, 210, "#9aa8bd")],
        [(250, 40, "#ff7ab6")],
    ]
    for i, row in enumerate(rows):
        y = 360 + i * 40
        s += f'<path d="M224 {y + 8} H236" stroke="#4a5a74" stroke-width="6" stroke-linecap="round"/>'
        for x, w, c in row:
            s += rr(x, y, w, 16, 8, c, 'opacity=".9"')
    # big prompt glyph: chevron + underscore, glowing
    g = '<g filter="url(#glow)">'
    g += '<path d="M268 594 L362 652 L268 710" stroke="#6af0b0" stroke-width="34" fill="none" stroke-linecap="round" stroke-linejoin="round"/>'
    g += '<path d="M410 712 H540" stroke="#6af0b0" stroke-width="30" stroke-linecap="round"/>'
    g += "</g>"
    s += g
    s += '<path d="M268 594 L362 652 L268 710" stroke="#e8fff4" stroke-width="10" fill="none" stroke-linecap="round" stroke-linejoin="round" opacity=".8"/>'
    s += gloss_band(C, 204, 254, 616, 30, 30, .35)
    return obj(s)


def a_forge(C, col):
    s = ""
    anvil = ("M330 470 L772 470 Q786 470 786 484 L786 538 L704 542 Q646 560 636 618 L636 676 L702 696 Q722 702 722 722 L722 762 "
             "L302 762 L302 722 Q302 702 322 696 L388 676 L388 618 Q378 560 320 548 Q246 540 182 492 Q240 472 330 470 Z")
    iron = C.lin([(0, "#8e97a3"), (.1, "#4a525c"), (.5, "#2a3038"), (1, "#121519")])
    s += P(anvil, iron, 'stroke="#07090b" stroke-width="5" stroke-linejoin="round"')
    s += P("M330 474 L772 474 Q782 474 782 484 L782 494 L300 494 Q250 492 196 490 Q244 476 330 474 Z", C.lin([(0, "#e6ecf2"), (1, "#8a939e")]))
    s += '<path d="M404 622 Q420 580 470 566 M620 622 Q604 580 556 566" stroke="#7a8490" stroke-opacity=".5" stroke-width="4" fill="none"/>'
    s += rr(660, 500, 30, 22, 4, "#0b0d10")
    # hot branch graph resting on the anvil
    hot = C.lin([(0, "#fff6c0"), (.35, "#ffc23a"), (.75, "#ff6a1a"), (1, "#c22a08")])
    g = f'<g filter="url(#glow)">'
    g += f'<path d="M430 452 V258 M430 400 Q430 330 520 322 Q600 316 600 250" stroke="{hot}" stroke-width="34" fill="none" stroke-linecap="round"/>'
    for nx, ny in ((430, 258), (600, 250), (430, 440)):
        g += circ(nx, ny, 40, C.rad([(0, "#ffffff"), (.4, "#ffe070"), (1, "#ff5a10")]), 'stroke="#a8200a" stroke-width="4"')
    g += "</g>"
    s += g
    s += circ(430, 258, 14, "#fffbe8") + circ(600, 250, 14, "#fffbe8") + circ(430, 440, 14, "#fffbe8")
    # sparks
    sp = []
    for i, (a, r1, r2) in enumerate(((-20, 70, 130), (10, 70, 120), (-50, 70, 150), (200, 66, 120), (230, 70, 110), (-75, 70, 120))):
        x1, y1 = polar(600, 250, r1, a)
        x2, y2 = polar(600, 250, r2, a)
        sp.append(f"M{f1(x1)} {f1(y1)} L{f1(x2)} {f1(y2)}")
    s += f'<path d="{" ".join(sp)}" stroke="#ffd25a" stroke-width="7" stroke-linecap="round"/>'
    for (x, y) in ((720, 300), (690, 196), (330, 330), (520, 200), (740, 240)):
        s += circ(x, y, 6, "#ffe27a")
    return obj(s)


def a_review(C, col):
    s = ""
    # stand
    s += P("M452 680 L572 680 L596 778 L428 778 Z", C.lin([(0, "#8a9098"), (.5, "#e8ecf0"), (1, "#7a8088")], 0, 0, 1, 0), 'stroke="#3a3f46" stroke-width="3"')
    s += rr(352, 770, 320, 30, 14, chrome(C), 'stroke="#3a3f46" stroke-width="3"')
    s += rr(204, 236, 616, 460, 34, C.lin([(0, "#3a3e44"), (1, "#0d0e10")]), 'stroke="#000" stroke-width="4"')
    s += rr(232, 264, 560, 404, 12, C.lin([(0, "#fbfaf7"), (1, "#e6e2da")]))
    # page mock
    s += rr(262, 292, 500, 40, 8, "#c9d3df")
    s += rr(262, 352, 230, 150, 10, C.lin([(0, "#9ec4ee"), (1, "#4a86c6")]))
    s += P("M262 470 L330 410 L380 452 L430 396 L492 470 V502 H262 Z", "#2f6a3a", 'opacity=".75"')
    for i in range(5):
        s += rr(516, 356 + i * 30, 230 - (i % 2) * 50, 14, 7, "#b4bcc6")
    for i in range(3):
        s += rr(262, 532 + i * 34, 470 - i * 80, 14, 7, "#b4bcc6")
    # red annotation: circle around the picture, arrow, scribble
    red = "#e3261f"
    s += f'<path d="M248 430 C240 340 330 322 400 330 C480 336 516 372 508 440 C500 512 410 526 340 518 C276 512 252 478 256 420" stroke="{red}" stroke-width="12" fill="none" stroke-linecap="round"/>'
    s += f'<path d="M700 600 Q640 540 552 512 M552 512 L590 506 M552 512 L572 544" stroke="{red}" stroke-width="12" fill="none" stroke-linecap="round" stroke-linejoin="round"/>'
    s += rr(232, 264, 560, 160, 12, C.lin([(0, "#fff", .25), (1, "#fff", 0)]))
    # stylus
    sty = ""
    sty += P("M0 0 L40 -12 L40 12 Z", "#2a2c30")
    sty += rr(38, -16, 330, 32, 16, C.lin([(0, "#f4f6f8"), (.4, "#c4cad2"), (1, "#6a7078")]), 'stroke="#3a3f46" stroke-width="2"')
    sty += rr(120, -16, 60, 32, 4, C.lin([(0, "#3a3e44"), (1, "#15171a")]))
    sty += rr(48, -12, 300, 7, 3, "#fff", 'opacity=".6"')
    s += f'<g transform="translate(690 600) rotate(-50) scale(.8)" filter="url(#ssh)">{sty}</g>'
    return obj(s)


def a_companion(C, col):
    s = ""
    rim = C.lin([(0, "#5a5f66"), (.15, "#d6dade"), (.5, "#8a9096"), (.85, "#d6dade"), (1, "#4a4f56")], 0, 0, 1, 0)
    s += rr(338, 196, 348, 640, 64, rim, 'stroke="#1a1c20" stroke-width="4"')
    s += rr(350, 208, 324, 616, 54, "#0a0b0d")
    s += rr(362, 220, 300, 592, 44, C.lin([(0, "#2b2f3a"), (1, "#14161c")]))
    s += rr(472, 236, 80, 22, 11, "#000")
    # tree rows
    for i in range(4):
        y = 300 + i * 46
        ind = (0, 26, 26, 52)[i]
        s += rr(392 + ind, y, 18, 18, 4, ("#ffb02e", "#6ab0ff", "#6ab0ff", "#9aa3ad")[i])
        s += rr(420 + ind, y + 2, 170 - ind, 14, 7, "#5a6070")
    # four-button quadrant
    btns = (("#3a86e8", 432, 572), ("#38b85a", 592, 572), ("#f08a24", 432, 718), ("#e2453a", 592, 718))
    for c, bx, by in btns:
        s += circ(bx, by, 62, C.rad([(0, light(c, .35)), (.7, c), (1, dark(c, .35))], cy=.3), f'stroke="{dark(c, .5)}" stroke-width="3"')
        s += f'<ellipse cx="{bx}" cy="{by - 30}" rx="38" ry="18" fill="#fff" opacity=".35"/>'
    w = 'stroke="#fff" stroke-width="10" fill="none" stroke-linecap="round" stroke-linejoin="round"'
    s += f'<path d="M432 540 V604 M400 572 H464 M432 540 L420 552 M432 540 L444 552 M432 604 L420 592 M432 604 L444 592 M400 572 L412 560 M400 572 L412 584 M464 572 L452 560 M464 572 L452 584" {w}/>'
    s += f'<circle cx="586" cy="566" r="22" {w}/><path d="M602 582 L622 602 M576 566 H596 M586 556 V576" {w}/>'
    s += f'<path d="M432 690 V746 M432 708 H458 V730 M432 690 H458" {w}/>' + circ(462, 708, 8, "#fff") + circ(462, 730, 8, "#fff") + circ(432, 688, 8, "#fff")
    s += f'<path d="M600 682 L574 722 H598 L584 756 L614 712 H590 Z" fill="#fff"/>'
    s += P("M372 230 H652 Q620 420 372 470 Z", "#fff", 'opacity=".06"')
    return obj(s)


def a_builder(C, col):
    s = ""
    bp = C.lin([(0, "#3a72c4"), (1, "#1c3e7e")])
    s += rr(212, 236, 600, 560, 18, bp, 'stroke="#0e2450" stroke-width="4"')
    cl = C.clip('<rect x="212" y="236" width="600" height="560" rx="18"/>')
    fine = " ".join(f"M{x} 236 V796" for x in range(232, 812, 20)) + " " + " ".join(f"M212 {y} H812" for y in range(256, 796, 20))
    bold = " ".join(f"M{x} 236 V796" for x in range(292, 812, 80)) + " " + " ".join(f"M212 {y} H812" for y in range(316, 796, 80))
    s += f'<g clip-path="{cl}"><path d="{fine}" stroke="#bcd6ff" stroke-opacity=".16" stroke-width="1.5"/><path d="{bold}" stroke="#bcd6ff" stroke-opacity=".3" stroke-width="2"/></g>'
    w = 'stroke="#f2f7ff" stroke-width="6" fill="none" stroke-linejoin="round"'
    s += f'<rect x="276" y="300" width="412" height="330" rx="16" {w}/><path d="M276 352 H688 M380 352 V630" {w}/>'
    s += circ(304, 326, 9, "none", 'stroke="#f2f7ff" stroke-width="4"') + circ(332, 326, 9, "none", 'stroke="#f2f7ff" stroke-width="4"')
    s += f'<rect x="404" y="378" width="256" height="70" rx="8" {w} stroke-dasharray="14 10"/>'
    s += f'<rect x="404" y="472" width="120" height="44" rx="22" {w}/><rect x="540" y="472" width="120" height="44" rx="22" {w}/>'
    for i in range(4):
        s += f'<path d="M298 {384 + i * 40} H360" stroke="#f2f7ff" stroke-width="6" stroke-linecap="round" opacity=".8"/>'
    # dimension line
    s += f'<path d="M276 670 H688 M276 652 V688 M688 652 V688 M276 670 L298 660 M276 670 L298 680 M688 670 L666 660 M688 670 L666 680" stroke="#ffe08a" stroke-width="5" fill="none"/>'
    # brass compass
    sq = C.lin([(0, "#ffb070", .75), (1, "#e06a20", .65)])
    s += f'<g filter="url(#ssh)"><path d="M236 776 L236 470 L540 776 Z M286 726 L286 590 L422 726 Z" fill="{sq}" fill-rule="evenodd" stroke="#8a3a08" stroke-width="3" stroke-linejoin="round"/>'
    s += "".join(f'<path d="M{236 + k * 20} 776 V{(760 if k % 5 else 748)}" stroke="#5a2404" stroke-width="2"/>' for k in range(1, 15))
    s += '<path d="M244 486 L244 768 L520 768" stroke="#fff" stroke-opacity=".45" stroke-width="3" fill="none"/></g>'
    leg = C.lin([(0, "#7a5010"), (.3, "#fff0b8"), (.55, "#d6a33a"), (1, "#7a5010")], 0, 0, 1, 0)
    cg = '<g filter="url(#ssh)">'
    cg += P("M632 300 L674 308 L608 712 L596 744 L582 708 Z", leg, 'stroke="#4a3008" stroke-width="3" stroke-linejoin="round"')
    cg += P("M646 306 L686 298 L774 690 L774 724 L750 698 Z", leg, 'stroke="#4a3008" stroke-width="3" stroke-linejoin="round"')
    cg += P("M596 740 L590 770 L602 740 Z", "#cfd6de", 'stroke="#3a3f46" stroke-width="2"')
    cg += rr(632, 210, 44, 84, 14, chrome(C), 'stroke="#2c3036" stroke-width="3"')
    for k in range(6):
        cg += f'<path d="M636 {222 + k * 12} H672" stroke="#4a5058" stroke-width="2.5"/>'
    cg += circ(658, 304, 24, brass(C), 'stroke="#4a3008" stroke-width="3"') + circ(658, 304, 8, "#4a3008")
    cg += "</g>"
    s += cg
    return obj(s)


def a_widgets(C, col):
    s = ""
    s += rr(224, 250, 576, 540, 64, C.lin([(0, "#ffffff"), (1, "#dfe4ec")]), 'stroke="#5a6478" stroke-width="3"')
    s += rr(232, 256, 560, 120, 58, "#fff", 'opacity=".6"')
    # toggle on
    tr = C.lin([(0, "#3ed06a"), (1, "#1f9a45")])
    s += rr(284, 310, 230, 116, 58, tr, 'stroke="#127a33" stroke-width="3"')
    s += rr(292, 316, 214, 40, 20, "#fff", 'opacity=".3"')
    s += f'<g filter="url(#ssh)">' + circ(456, 368, 50, C.lin([(0, "#ffffff"), (1, "#dfe3ea")]), 'stroke="#8a94a6" stroke-width="2"') + "</g>"
    # star rating row (right)
    for i in range(3):
        cx, cy = 580 + i * 62, 368
        pts = []
        for k in range(10):
            r_ = 28 if k % 2 == 0 else 12
            px, py = polar(cx, cy, r_, -90 + k * 36)
            pts.append(f"{f1(px)} {f1(py)}")
        fill = C.lin([(0, "#ffe27a"), (1, "#f0a020")]) if i < 2 else "#d4d9e2"
        s += f'<path d="M{" L".join(pts)} Z" fill="{fill}" stroke="{"#b07010" if i < 2 else "#9aa3b2"}" stroke-width="3" stroke-linejoin="round"/>'
    # slider
    s += rr(284, 492, 456, 24, 12, "#c4cbd6", 'stroke="#8a94a6" stroke-width="2"')
    s += rr(284, 492, 300, 24, 12, C.lin([(0, "#6aa8ff"), (1, "#2a6ad8")]))
    s += f'<g filter="url(#ssh)">' + circ(584, 504, 42, C.lin([(0, "#ffffff"), (1, "#dfe3ea")]), 'stroke="#8a94a6" stroke-width="2"') + circ(584, 504, 12, "#2a6ad8", 'opacity=".25"') + "</g>"
    # checkbox, radio, button
    s += rr(284, 600, 104, 104, 24, C.lin([(0, "#5a9cff"), (1, "#2058c8")]), 'stroke="#173f94" stroke-width="3"')
    s += '<path d="M310 654 L332 678 L364 626" stroke="#fff" stroke-width="15" fill="none" stroke-linecap="round" stroke-linejoin="round"/>'
    s += circ(470, 652, 50, "#fff", 'stroke="#2058c8" stroke-width="10"') + circ(470, 652, 24, C.rad([(0, "#6aa8ff"), (1, "#2058c8")]))
    btn = C.lin([(0, "#ff9a5a"), (.5, "#ee6a2a"), (1, "#c44a14")])
    s += rr(552, 610, 188, 86, 43, btn, 'stroke="#8a300a" stroke-width="3"')
    s += rr(562, 616, 168, 32, 16, "#fff", 'opacity=".35"')
    s += '<path d="M602 654 H690" stroke="#fff" stroke-width="12" stroke-linecap="round"/>'
    return obj(s)


def a_music(C, col):
    s = ""
    cx, cy, R = 588, 500, 250
    vinyl = C.rad([(0, "#2a2a30"), (.5, "#121216"), (1, "#050507")])
    s += circ(cx, cy, R, vinyl, 'stroke="#000" stroke-width="3"')
    grooves = " ".join(f"M{cx - r} {cy} A{r} {r} 0 1 0 {cx + r} {cy} A{r} {r} 0 1 0 {cx - r} {cy}" for r in range(96, R - 6, 7))
    s += f'<path d="{grooves}" fill="none" stroke="#3c3c46" stroke-width="1.6" opacity=".9"/>'
    for a0 in (-60, 120):
        p1 = polar(cx, cy, R, a0)
        p2 = polar(cx, cy, R, a0 + 34)
        s += P(f"M{cx} {cy} L{f1(p1[0])} {f1(p1[1])} A{R} {R} 0 0 1 {f1(p2[0])} {f1(p2[1])} Z", "#d8c8ff", 'opacity=".16"')
    lab = C.rad([(0, "#ffb0d8"), (.6, "#e0407e"), (1, "#8a1a4a")])
    s += circ(cx, cy, 84, lab, 'stroke="#5a0a2a" stroke-width="3"')
    s += circ(cx, cy, 58, "none", 'stroke="#ffe0ee" stroke-opacity=".5" stroke-width="2"')
    s += circ(cx, cy, 11, "#0a0a0c")
    # sleeve in front
    sl = C.lin([(0, "#f7d27a"), (.5, "#e88a3a"), (1, "#b2324a")], 0, 0, 1, 1)
    s += f'<g filter="url(#ssh)">'
    s += rr(196, 262, 440, 476, 14, sl, 'stroke="#5a1a2a" stroke-width="4"')
    s += circ(416, 448, 120, C.rad([(0, "#fff6d0", .9), (1, "#ffd27a", .3)]))
    for i in range(6):
        y = 588 + i * 22
        s += f'<path d="M196 {y} Q420 {y - 40} 636 {y}" stroke="#7a1a3a" stroke-opacity="{.15 + i * .08}" stroke-width="10" fill="none"/>'
    note = C.lin([(0, "#3a1a2a"), (1, "#1a0a12")])
    s += P("M360 380 L520 346 V560 Q520 600 478 606 Q440 610 434 584 Q430 556 470 548 Q486 546 494 552 V420 L386 444 V588 Q386 628 344 634 Q306 638 300 612 Q296 584 336 576 Q352 574 360 580 Z", note)
    s += rr(196, 262, 440, 70, 14, "#fff", 'opacity=".18"')
    s += "</g>"
    return obj(s)


def a_videocut(C, col):
    s = ""
    slate = C.lin([(0, "#3a3e46"), (1, "#121418")])
    s += rr(226, 420, 572, 380, 26, slate, 'stroke="#000" stroke-width="4"')
    s += f'<path d="M256 546 H768 M256 640 H768 M512 546 V734 M256 734 H768" stroke="#f2f2ee" stroke-opacity=".8" stroke-width="5"/>'
    for (x, y, w) in ((276, 580, 170), (556, 580, 150), (276, 674, 120), (556, 674, 180), (276, 756, 260)):
        s += f'<path d="M{x} {y} q{w * .25} -14 {w * .5} 0 t{w * .5} 0" stroke="#f2f2ee" stroke-opacity=".55" stroke-width="7" fill="none" stroke-linecap="round"/>'
    def stripes(x, y, w, h, clip_id):
        out = f'<g clip-path="{clip_id}">' + rr(x, y, w, h, 0, "#f6f6f2")
        for k in range(-2, 9):
            px = x + k * 80
            out += P(f"M{px} {y + h} L{px + 40} {y} H{px + 80} L{px + 40} {y + h} Z", "#15171b")
        return out + "</g>"
    c1 = C.clip('<rect x="226" y="350" width="572" height="70" rx="10"/>')
    s += stripes(226, 350, 572, 70, c1) + rr(226, 350, 572, 70, 10, "none", 'stroke="#000" stroke-width="4"')
    s += gloss_band(C, 230, 352, 564, 22, 8, .3)
    arm = '<g transform="rotate(-16 240 344)">'
    c2 = C.clip('<rect x="226" y="270" width="572" height="70" rx="10"/>')
    arm += stripes(226, 270, 572, 70, c2) + rr(226, 270, 572, 70, 10, "none", 'stroke="#000" stroke-width="4"')
    arm += gloss_band(C, 230, 272, 564, 22, 8, .35) + "</g>"
    s += f'<g filter="url(#ssh)">{arm}</g>'
    s += circ(252, 344, 22, chrome(C), 'stroke="#2a2d32" stroke-width="3"') + circ(252, 344, 7, "#2a2d32")
    s += gloss_band(C, 232, 424, 560, 60, 22, .18)
    film = '<g transform="translate(-30 110) rotate(-10 700 720)">'
    film += rr(560, 650, 330, 120, 8, C.lin([(0, "#c07a2a"), (.5, "#7a3e10"), (1, "#3a1a06")]), 'stroke="#2a1204" stroke-width="3"')
    for k in range(9):
        film += rr(572 + k * 36, 660, 18, 16, 3, "#f2e6d0") + rr(572 + k * 36, 744, 18, 16, 3, "#f2e6d0")
    for k in range(3):
        film += rr(574 + k * 104, 684, 92, 52, 4, C.lin([(0, "#ffd08a", .9), (1, "#b8682a", .9)]))
    film += "</g>"
    s += f'<g filter="url(#ssh)">{film}</g>'
    return obj(s)


def a_paint(C, col):
    s = ""
    pal = ("M300 300 C520 166 846 250 834 474 C826 624 700 654 640 624 C588 598 556 640 598 700 C640 772 560 838 424 806 "
           "C254 766 168 520 300 300 Z M400 650 A44 40 0 1 0 400.1 650 Z")
    s += P(pal, C.lin([(0, "#f2c88a"), (.55, "#c98a4a"), (1, "#8a5422")], 0, 0, 1, 1), 'fill-rule="evenodd" stroke="#4a2a0c" stroke-width="5"')
    cl = C.clip(f'<path d="{pal}" fill-rule="evenodd" clip-rule="evenodd"/>')
    grain = " ".join(f"M150 {y} C350 {y - 40} 600 {y + 40} 900 {y - 10}" for y in range(240, 860, 26))
    s += f'<g clip-path="{cl}"><path d="{grain}" stroke="#7a4a1c" stroke-opacity=".22" stroke-width="2.5" fill="none"/></g>'
    s += P("M312 316 C520 190 820 262 812 470", "none", 'stroke="#fff4dc" stroke-opacity=".6" stroke-width="6" stroke-linecap="round"')
    dabs = (("#e8322a", 330, 420), ("#f58a1e", 420, 330), ("#f5cf2a", 540, 290), ("#3cb04a", 660, 320), ("#2a74d8", 750, 420), ("#7a3ac8", 300, 540), ("#fbfbf7", 728, 540))
    for i, (c, x, y) in enumerate(dabs):
        blob = []
        for k in range(12):
            r_ = 46 + (8 if (k + i) % 3 == 0 else 0) - (5 if (k + i) % 4 == 0 else 0)
            px, py = polar(x, y, r_, k * 30)
            blob.append(f"{f1(px)} {f1(py)}")
        s += f'<path d="M{" L".join(blob)} Z" fill="{C.rad([(0, light(c, .5)), (.6, c), (1, dark(c, .3))], cx=.4, cy=.35)}" stroke="{dark(c, .45)}" stroke-width="3" stroke-linejoin="round"/>'
        s += f'<ellipse cx="{x - 14}" cy="{y - 18}" rx="14" ry="8" fill="#fff" opacity=".7" transform="rotate(-30 {x - 14} {y - 18})"/>'
    # brush
    br = ""
    br += P("M0 0 Q30 -26 80 -22 L80 22 Q30 26 0 0 Z", C.lin([(0, "#6aa8ff"), (.5, "#2a64d0"), (1, "#123a8a")]), 'stroke="#0e2a64" stroke-width="2.5"')
    br += P("M60 -22 L80 -22 L80 22 L60 22 Q66 0 60 -22 Z", "#4a3420")
    br += rr(80, -24, 80, 48, 6, chrome(C, False), 'stroke="#3a3f46" stroke-width="2.5"')
    br += f'<path d="M100 -24 V24 M140 -24 V24" stroke="#5a6068" stroke-width="2.5"/>'
    br += P("M160 -20 Q300 -14 420 -8 Q440 0 420 8 Q300 14 160 20 Z", C.lin([(0, "#ff7a5a"), (.4, "#d8301a"), (1, "#7a1208")]), 'stroke="#5a0e06" stroke-width="2.5"')
    br += P("M170 -12 Q300 -8 410 -4", "none", 'stroke="#fff" stroke-opacity=".5" stroke-width="4"')
    s += f'<g transform="translate(470 600) rotate(-36)" filter="url(#ssh)">{br}</g>'
    return obj(s)


def a_reader(C, col):
    s = ""
    s += P("M186 344 Q186 324 206 322 L512 352 L818 322 Q838 324 838 344 V764 Q838 784 818 784 H206 Q186 784 186 764 Z", C.lin([(0, "#8a5a32"), (1, "#4a2a12")]), 'stroke="#2a1608" stroke-width="4"')
    for i in range(4):
        off = 10 + i * 8
        s += P(f"M512 {770 - i * 6} C430 {730 - i * 6} 310 {730 - i * 6} {214 + i * 2} {756 - i * 6}", "none", 'stroke="#d8c8a0" stroke-width="7"')
        s += P(f"M512 {770 - i * 6} C594 {730 - i * 6} 714 {730 - i * 6} {810 - i * 2} {756 - i * 6}", "none", 'stroke="#d8c8a0" stroke-width="7"')
    lp = C.lin([(0, "#e2d6bc"), (.25, "#fbf6ea"), (.85, "#f5eedc"), (1, "#c8b896")], 0, 0, 1, 0)
    rp = C.lin([(0, "#c8b896"), (.15, "#f5eedc"), (.75, "#fbf6ea"), (1, "#e2d6bc")], 0, 0, 1, 0)
    s += P("M512 360 C430 314 300 312 222 342 V722 C300 692 430 694 512 738 Z", lp, 'stroke="#8a7a5a" stroke-width="3"')
    s += P("M512 360 C594 314 724 312 802 342 V722 C724 692 594 694 512 738 Z", rp, 'stroke="#8a7a5a" stroke-width="3"')
    lines = []
    for i in range(8):
        y0 = 402 + i * 38
        lines.append(f"M262 {y0 - 2} C330 {y0 - 18} 420 {y0 - 16} {476 - (40 if i == 7 else 0)} {y0 + 4}")
        lines.append(f"M548 {y0 + 4} C604 {y0 - 16} 694 {y0 - 18} {762 - (60 if i in (3, 7) else 0)} {y0 - 2}")
    s += f'<path d="{" ".join(lines)}" stroke="#5a5040" stroke-opacity=".55" stroke-width="7" fill="none" stroke-linecap="round"/>'
    # drop cap on the left page
    s += rr(262, 390, 52, 60, 6, "#b02a2a")
    s += P("M512 360 V738", "none", 'stroke="#6a5a3a" stroke-opacity=".5" stroke-width="4"')
    s += P("M498 360 Q512 372 526 360 V738 Q512 748 498 738 Z", C.lin([(0, "#000", .18), (.5, "#000", 0), (1, "#000", .18)], 0, 0, 1, 0))
    # ribbon
    s += P("M520 700 L550 700 L552 846 L536 828 L518 846 Z", C.lin([(0, "#e0403a"), (1, "#8a1410")], 0, 0, 1, 0), 'stroke="#5a0a08" stroke-width="2.5"')
    return obj(s)


def a_pdf(C, col):
    s = ""
    pg = C.lin([(0, "#ffffff"), (1, "#ebe7df")])
    s += P("M272 210 H648 L752 314 V794 Q752 816 730 816 H294 Q272 816 272 794 Z", pg, 'stroke="#6a6458" stroke-width="4" stroke-linejoin="round"')
    s += P("M648 210 V292 Q648 314 670 314 H752 Z", C.lin([(0, "#d4cfc4"), (1, "#fffdf8")], 0, 0, 1, 1), 'stroke="#6a6458" stroke-width="4" stroke-linejoin="round"')
    s += P("M648 314 L752 314 L752 334 Z", "#000", 'opacity=".08"')
    s += rr(318, 258, 220, 26, 10, "#c43a2a")
    s += rr(318, 302, 290, 14, 7, "#a9a39a")
    pic = C.clip('<rect x="318" y="340" width="388" height="150" rx="10"/>')
    s += f'<g clip-path="{pic}">' + rr(318, 340, 388, 150, 0, C.lin([(0, "#8ec0f0"), (1, "#dcecf8")]))
    s += circ(640, 390, 26, "#ffe27a")
    s += P("M318 490 L400 420 L470 470 L560 396 L706 490 Z", C.lin([(0, "#4a9a5a"), (1, "#2a6a3a")])) + "</g>"
    s += rr(318, 340, 388, 150, 10, "none", 'stroke="#6a6458" stroke-width="3"')
    for i in range(4):
        s += rr(318, 516 + i * 30, 388 - (i % 3) * 60, 14, 7, "#bdb7ad")
    # red band across the page
    band = C.lin([(0, "#f05a48"), (.5, "#c8241c"), (1, "#8a120e")])
    s += f'<g filter="url(#ssh)">'
    s += P("M236 650 H788 V726 H236 Z", band, 'stroke="#5a0806" stroke-width="3"')
    s += P("M236 726 L272 726 L272 746 Z", "#5a0806")
    s += P("M788 726 L752 726 L752 746 Z", "#5a0806")
    s += '<path d="M244 660 H780 M244 716 H780" stroke="#ffd0c8" stroke-opacity=".6" stroke-width="2.5" stroke-dasharray="10 8"/>'
    # stylised swirl (document symbol) on the band
    s += P("M470 704 C430 704 452 668 486 664 C540 658 520 712 560 704 C596 698 588 668 612 668", "none", 'stroke="#fff" stroke-width="9" stroke-linecap="round"')
    s += "</g>"
    s += P("M330 786 C360 756 380 800 410 772 C430 754 440 792 470 774 C500 756 520 790 560 770", "none", 'stroke="#1a3a8a" stroke-width="6" stroke-linecap="round"')
    return obj(s)


def a_setup(C, col):
    s = ""
    kraft_d = C.lin([(0, "#6a4418"), (1, "#3a2408")])
    # back flaps
    s += P("M290 470 L360 330 L668 330 L734 470 Z", C.lin([(0, "#c8925a"), (1, "#9a6a34")]), 'stroke="#4a2c0c" stroke-width="4" stroke-linejoin="round"')
    s += P("M300 470 L728 470 L700 410 L326 410 Z", kraft_d)
    # arrow going in
    ar = C.lin([(0, "#9ef0a8"), (.45, "#3cc45a"), (1, "#16803a")], 0, 0, 1, 0)
    s += f'<g filter="url(#ssh)"><path d="M458 196 H566 V424 H648 L512 584 L376 424 H458 Z" fill="{ar}" stroke="#0d5a26" stroke-width="5" stroke-linejoin="round"/>'
    s += '<path d="M470 210 H490 V436 H420" stroke="#fff" stroke-opacity=".55" stroke-width="8" fill="none" stroke-linejoin="round"/></g>'
    # front of box
    front = C.lin([(0, "#e2ae6e"), (.5, "#c88c4c"), (1, "#9a6630")])
    s += P("M290 470 H734 L716 808 Q714 822 700 822 H324 Q310 822 308 808 Z", front, 'stroke="#4a2c0c" stroke-width="4" stroke-linejoin="round"')
    # left/right front flaps folded out
    s += P("M290 470 L196 560 L232 586 L310 520 Z", C.lin([(0, "#d8a060"), (1, "#a87038")]), 'stroke="#4a2c0c" stroke-width="4" stroke-linejoin="round"')
    s += P("M734 470 L828 560 L792 586 L714 520 Z", C.lin([(0, "#d8a060"), (1, "#a87038")]), 'stroke="#4a2c0c" stroke-width="4" stroke-linejoin="round"')
    s += rr(468, 470, 88, 352, 0, C.lin([(0, "#e9dcc0", .85), (1, "#c9b890", .85)]), 'stroke="#8a7650" stroke-width="2"')
    s += '<path d="M300 500 H724" stroke="#fff" stroke-opacity=".35" stroke-width="4"/>'
    # label with a small gear
    s += rr(586, 690, 110, 80, 8, "#f8f4ea", 'stroke="#6a5a3a" stroke-width="3"')
    gear = []
    for k in range(16):
        r_ = 26 if k % 2 == 0 else 19
        px, py = polar(641, 730, r_, k * 22.5)
        gear.append(f"{f1(px)} {f1(py)}")
    s += f'<path d="M{" L".join(gear)} Z" fill="#5a6a7a"/>' + circ(641, 730, 8, "#f8f4ea")
    return obj(s)


def a_dashboard(C, col):
    s = ""
    cx, cy = 512, 528
    s += circ(cx, cy, 316, chrome(C, False), 'stroke="#2a2e34" stroke-width="4"')
    s += circ(cx, cy, 300, C.lin([(0, "#3a4048"), (1, "#c8ced6")]))
    face = C.rad([(0, "#2a3a40"), (.8, "#0e171b"), (1, "#05090b")], cy=.4)
    s += circ(cx, cy, 280, face)
    # color arc, 135deg to 405deg
    segs = (("#2ecc71", 135, 255), ("#f4d03f", 255, 330), ("#e74c3c", 330, 405))
    for c, a0, a1 in segs:
        p0 = polar(cx, cy, 236, a0)
        p1 = polar(cx, cy, 236, a1)
        large = 1 if a1 - a0 > 180 else 0
        s += f'<path d="M{f1(p0[0])} {f1(p0[1])} A236 236 0 {large} 1 {f1(p1[0])} {f1(p1[1])}" stroke="{c}" stroke-width="22" fill="none"/>'
    ticks_major, ticks_minor = [], []
    for i in range(41):
        a = 135 + i * 270 / 40
        maj = i % 5 == 0
        x1, y1 = polar(cx, cy, 214, a)
        x2, y2 = polar(cx, cy, 178 if maj else 196, a)
        (ticks_major if maj else ticks_minor).append(f"M{f1(x1)} {f1(y1)} L{f1(x2)} {f1(y2)}")
    s += f'<path d="{" ".join(ticks_major)}" stroke="#f2f6f8" stroke-width="9" stroke-linecap="round"/>'
    s += f'<path d="{" ".join(ticks_minor)}" stroke="#a8b4ba" stroke-width="4"/>'
    # mini bars
    for i, h in enumerate((40, 64, 52, 86)):
        s += rr(446 + i * 36, 700 - h, 24, h, 4, C.lin([(0, "#7ae8ff"), (1, "#1a8aa8")]))
    # needle
    ang = 300
    tip = polar(cx, cy, 232, ang)
    l = polar(cx, cy, 16, ang - 90)
    r_ = polar(cx, cy, 16, ang + 90)
    tail = polar(cx, cy, 50, ang + 180)
    s += f'<g filter="url(#ssh)"><path d="M{f1(tip[0])} {f1(tip[1])} L{f1(l[0])} {f1(l[1])} L{f1(tail[0])} {f1(tail[1])} L{f1(r_[0])} {f1(r_[1])} Z" fill="{C.lin([(0, "#ff7a5a"), (1, "#c81a10")])}" stroke="#6a0a06" stroke-width="2.5"/>'
    s += circ(cx, cy, 36, chrome(C, False), 'stroke="#2a2e34" stroke-width="3"') + circ(cx, cy, 12, "#2a2e34") + "</g>"
    # glass
    s += P(f"M{cx - 250} {cy - 40} A280 280 0 0 1 {cx + 250} {cy - 40} Q{cx} {cy - 120} {cx - 250} {cy - 40} Z", "#fff", 'opacity=".12"')
    return obj(s)


def a_monitor(C, col):
    s = ""
    s += rr(206, 252, 612, 520, 52, C.lin([(0, "#e8ecf0"), (.06, "#b4bcc4"), (1, "#5a6068")]), 'stroke="#2a2e34" stroke-width="4"')
    s += rr(246, 290, 532, 400, 30, "#0a0c0e")
    scr = C.rad([(0, "#14522e"), (.7, "#072615"), (1, "#020b06")], cy=.45, r=.7)
    s += rr(260, 304, 504, 372, 22, scr)
    cl = C.clip('<rect x="260" y="304" width="504" height="372" rx="22"/>')
    grid = " ".join(f"M{x} 304 V676" for x in range(296, 764, 48)) + " " + " ".join(f"M260 {y} H764" for y in range(340, 676, 48))
    s += f'<g clip-path="{cl}"><path d="{grid}" stroke="#5aff9a" stroke-opacity=".14" stroke-width="2"/>'
    pts = [(260, 560), (310, 548), (350, 570), (390, 520), (420, 540), (450, 430), (476, 600), (504, 470), (540, 510), (580, 380), (612, 520), (650, 490), (690, 540), (730, 450), (764, 480)]
    line = "M" + " L".join(f"{x} {y}" for x, y in pts)
    s += P(line + " L764 676 L260 676 Z", C.lin([(0, "#5aff9a", .35), (1, "#5aff9a", 0)]))
    s += f'<g filter="url(#glow)"><path d="{line}" stroke="#7affb0" stroke-width="9" fill="none" stroke-linejoin="round" stroke-linecap="round"/></g>'
    s += f'<path d="{line}" stroke="#eafff2" stroke-width="3" fill="none" stroke-linejoin="round"/>'
    s += P("M260 304 H764 V380 Q500 330 260 420 Z", "#fff", 'opacity=".07"') + "</g>"
    # controls on the bezel
    for i, c in enumerate(("#4dff7a", "#ffb02e")):
        s += circ(290 + i * 34, 728, 10, C.rad([(0, "#fff"), (.4, c), (1, dark(c, .5))]))
    for kx in (660, 730):
        s += circ(kx, 728, 22, chrome(C, False), 'stroke="#2a2e34" stroke-width="3"')
        s += f'<path d="M{kx} 710 V724" stroke="#2a2e34" stroke-width="4" stroke-linecap="round"/>'
    s += gloss_band(C, 214, 258, 596, 30, 40, .5)
    return obj(s)


def a_clock(C, col):
    s = ""
    cx, cy = 512, 518
    s += circ(cx, cy, 322, chrome(C, False), 'stroke="#2a2e34" stroke-width="4"')
    s += circ(cx, cy, 300, C.lin([(0, "#5a6068"), (1, "#e6eaee")]))
    s += circ(cx, cy, 288, C.rad([(0, "#ffffff"), (.85, "#f2f3f0"), (1, "#d4d8da")]))
    maj, mnr = [], []
    for i in range(60):
        a = i * 6
        big = i % 5 == 0
        x1, y1 = polar(cx, cy, 266, a)
        x2, y2 = polar(cx, cy, 222 if big else 250, a)
        (maj if big else mnr).append(f"M{f1(x1)} {f1(y1)} L{f1(x2)} {f1(y2)}")
    s += f'<path d="{" ".join(maj)}" stroke="#1c2024" stroke-width="13"/>'
    s += f'<path d="{" ".join(mnr)}" stroke="#4a5058" stroke-width="4"/>'
    def hand(angle, length, width, tailing, fill):
        t = polar(cx, cy, length, angle)
        l = polar(cx, cy, width, angle - 90)
        r_ = polar(cx, cy, width, angle + 90)
        b = polar(cx, cy, tailing, angle + 180)
        return f'<path d="M{f1(t[0])} {f1(t[1])} L{f1(l[0])} {f1(l[1])} L{f1(b[0])} {f1(b[1])} L{f1(r_[0])} {f1(r_[1])} Z" fill="{fill}"/>'
    hands = hand(-90 + 300, 150, 16, 36, "#15181c") + hand(-90 + 60, 230, 12, 40, "#15181c")
    s += f'<g filter="url(#ssh)">{hands}'
    sec = 170
    t = polar(cx, cy, 250, -90 + sec)
    b = polar(cx, cy, 64, -90 + sec + 180)
    s += f'<path d="M{f1(b[0])} {f1(b[1])} L{f1(t[0])} {f1(t[1])}" stroke="#e0261c" stroke-width="6" stroke-linecap="round"/>'
    s += circ(b[0], b[1], 13, "#e0261c")
    s += circ(cx, cy, 18, "#e0261c") + circ(cx, cy, 6, "#fbe0d8") + "</g>"
    s += P(f"M{cx - 270} {cy - 30} A288 288 0 0 1 {cx + 200} {cy - 210} Q{cx - 60} {cy - 150} {cx - 270} {cy - 30} Z", "#fff", 'opacity=".45"')
    return obj(s)


SEG = {"0": "abcdef", "1": "bc", "2": "abged", "3": "abgcd", "4": "fgbc", "5": "afgcd", "6": "afgedc", "7": "abc", "8": "abcdefg", "9": "abcdfg"}


def seg_digit(x, y, w, h, t, d, fill):
    hh = h / 2
    def hseg(yy):
        return f"M{x + t * .6} {yy} L{x + t * 1.1} {yy - t / 2} H{x + w - t * 1.1} L{x + w - t * .6} {yy} L{x + w - t * 1.1} {yy + t / 2} H{x + t * 1.1} Z"
    def vseg(xx, y0, y1):
        return f"M{xx} {y0 + t * .6} L{xx + t / 2} {y0 + t * 1.1} V{y1 - t * 1.1} L{xx} {y1 - t * .6} L{xx - t / 2} {y1 - t * 1.1} V{y0 + t * 1.1} Z"
    segs = {"a": hseg(y + t / 2), "g": hseg(y + hh), "d": hseg(y + h - t / 2),
            "f": vseg(x + t / 2, y, y + hh), "b": vseg(x + w - t / 2, y, y + hh),
            "e": vseg(x + t / 2, y + hh, y + h), "c": vseg(x + w - t / 2, y + hh, y + h)}
    on = " ".join(segs[k] for k in SEG[d])
    off = " ".join(segs[k] for k in "abcdefg" if k not in SEG[d])
    return P(off, fill, 'opacity=".08"') + P(on, fill)


def a_calculator(C, col):
    s = ""
    s += rr(270, 196, 484, 640, 56, C.lin([(0, "#6a707a"), (.08, "#4a4f58"), (1, "#1c1e22")]), 'stroke="#0a0b0d" stroke-width="4"')
    s += rr(276, 200, 472, 40, 40, "#fff", 'opacity=".18"')
    s += rr(306, 240, 412, 150, 20, "#14161a")
    lcd = C.lin([(0, "#b8c8a4"), (1, "#d8e4c4")])
    s += rr(318, 252, 388, 126, 14, lcd)
    s += rr(318, 252, 388, 20, 10, "#000", 'opacity=".12"')
    ink = "#1e2a1a"
    for x, d in ((476, "3"), (566, "1"), (638, "4")):
        s += seg_digit(x, 274, 56, 88, 13, d, ink)
    s += circ(552, 356, 8, ink)
    kx0, ky0, kw, kh, gx, gy = 306, 424, 86, 78, 22, 22
    for r in range(4):
        for c in range(4):
            x, y = kx0 + c * (kw + gx), ky0 + r * (kh + gy)
            if c == 3:
                base = "#f39a2a"
            elif r == 0:
                base = "#a8adb5"
            else:
                base = "#3c4048"
            s += rr(x, y + 6, kw, kh, 20, dark(base, .5))
            s += rr(x, y, kw, kh, 20, C.lin([(0, light(base, .3)), (1, dark(base, .15))]), f'stroke="{dark(base, .55)}" stroke-width="2.5"')
            s += rr(x + 8, y + 5, kw - 16, 22, 11, "#fff", 'opacity=".25"')
            if c == 3:
                cxk, cyk = x + kw / 2, y + kh / 2
                w = 'stroke="#fff" stroke-width="9" stroke-linecap="round"'
                if r == 0:
                    s += f'<path d="M{cxk - 18} {cyk} H{cxk + 18}" {w}/>' + circ(cxk, cyk - 16, 6, "#fff") + circ(cxk, cyk + 16, 6, "#fff")
                elif r == 1:
                    s += f'<path d="M{cxk - 15} {cyk - 15} L{cxk + 15} {cyk + 15} M{cxk + 15} {cyk - 15} L{cxk - 15} {cyk + 15}" {w}/>'
                elif r == 2:
                    s += f'<path d="M{cxk - 18} {cyk} H{cxk + 18} M{cxk} {cyk - 18} V{cyk + 18}" {w}/>'
                else:
                    s += f'<path d="M{cxk - 18} {cyk - 9} H{cxk + 18} M{cxk - 18} {cyk + 9} H{cxk + 18}" {w}/>'
            else:
                cxk, cyk = x + kw / 2, y + kh / 2
                s += circ(cxk, cyk, 6, "#fff" if r else "#2a2d32", 'opacity=".55"')
    return obj(s)


def a_maps(C, col):
    s = P("M232 300 L418 236 L606 300 L792 236 V724 L606 788 L418 724 L232 788 Z", C.lin([(0, "#fbf8ee"), (1, "#dcd5c0")]), 'stroke="#6b6248" stroke-width="4" stroke-linejoin="round"')
    cl = C.clip('<path d="M232 300 L418 236 L606 300 L792 236 V724 L606 788 L418 724 L232 788 Z"/>')
    s += f'<g clip-path="{cl}">'
    s += P("M232 600 C360 520 430 700 560 640 S720 520 800 560 V800 H232 Z", C.lin([(0, "#8cc4e8"), (1, "#4a90c4")]))
    s += P("M232 300 L418 236 V430 C350 470 290 440 232 470 Z", "#a9d08a")
    s += '<path d="M260 780 C340 600 470 560 520 460 S640 340 800 330" stroke="#c9a23c" stroke-width="44" fill="none"/>'
    s += '<path d="M260 780 C340 600 470 560 520 460 S640 340 800 330" stroke="#ffe58a" stroke-width="30" fill="none"/>'
    s += P("M418 200 V760 L606 820 V280 Z", "#000", 'opacity=".07"') + "</g>"
    pin = C.lin([(0, "#ff7a62"), (.5, "#e23a2a"), (1, "#9c1c14")])
    s += f'<g filter="url(#ssh)">' + P("M560 624 C500 520 452 470 452 396 A108 108 0 0 1 668 396 C668 470 620 520 560 624 Z", pin, 'stroke="#6e120c" stroke-width="4"')
    s += circ(560, 396, 44, C.lin([(0, "#ffffff"), (1, "#dcdcdc")])) + "</g>"
    s += f'<ellipse cx="524" cy="344" rx="34" ry="18" fill="#fff" opacity=".45" transform="rotate(-35 524 344)"/>'
    return obj(s)


def a_news(C, col):
    s = P("M716 330 H790 V730 A54 54 0 0 1 736 784 H700 Z", C.lin([(0, "#d8d2c2"), (1, "#b3ab96")]), 'stroke="#6e664f" stroke-width="4"')
    s += rr(236, 244, 486, 540, 20, C.lin([(0, "#fffdf6"), (1, "#e9e4d4")]), 'stroke="#6e664f" stroke-width="4"')
    s += rr(278, 288, 402, 62, 8, C.lin([(0, light(col, .25)), (1, dark(col, .15))]))
    s += rr(278, 384, 188, 160, 10, C.lin([(0, "#9cc6e2"), (.6, "#d7e8ee"), (.62, "#7fa05a"), (1, "#55753a")]), 'stroke="#5a6a70" stroke-width="3"')
    ink = "#5c574a"
    for i in range(5):
        s += rr(494, 388 + i * 34, 186 if i < 4 else 120, 14, 7, ink, 'opacity=".75"')
    for i in range(5):
        s += rr(278, 580 + i * 34, 402 if i < 4 else 250, 14, 7, ink, 'opacity=".6"')
    wave = C.lin([(0, "#ffb45a"), (1, "#e2660e")])
    s += f'<g filter="url(#ssh)">' + circ(690, 700, 96, wave, 'stroke="#8a3a04" stroke-width="4"') + circ(654, 736, 14, "#fff")
    s += '<path d="M640 694 A56 56 0 0 1 696 750 M640 654 A96 96 0 0 1 736 750" stroke="#fff" stroke-width="18" fill="none" stroke-linecap="round"/></g>'
    return obj(s)


def a_player(C, col):
    s = rr(212, 270, 600, 400, 40, C.lin([(0, "#5c6068"), (.1, "#2c2f35"), (1, "#141519")]), 'stroke="#08090b" stroke-width="4"')
    s += rr(240, 298, 544, 344, 18, C.lin([(0, "#2a2358"), (.55, "#8a3a78"), (1, "#f08a4a")], 0, 0, 1, 1))
    s += P("M240 316 A18 18 0 0 1 258 298 H766 A18 18 0 0 1 784 316 V380 Q500 400 240 520 Z", "#fff", 'opacity=".13"')
    s += P("M452 670 H572 L596 748 H428 Z", C.lin([(0, "#3a3d44"), (1, "#7a7f88")])) + rr(368, 744, 288, 34, 17, chrome(C), 'stroke="#3a3e45" stroke-width="3"')
    s += f'<g filter="url(#ssh)">' + circ(512, 470, 112, C.lin([(0, "#ffffff"), (1, "#cfd4dc")]), 'stroke="#4a4f58" stroke-width="4"')
    s += P("M476 404 L590 470 L476 536 Z", C.lin([(0, light(col, .2)), (1, dark(col, .2))]), 'stroke-linejoin="round"') + "</g>"
    return obj(s)


def a_term(C, col):
    s, (x, y, w, h) = window(C, "#6a7280", 212, 250, 600, 540)
    s += rr(x, y, w, h, 16, C.lin([(0, "#20252c"), (1, "#0c0f13")]), 'stroke="#05070a" stroke-width="3"')
    s += rr(x + 6, y + 6, w - 12, 60, 12, "#fff", 'opacity=".06"')
    s += f'<g filter="url(#glow)"><path d="M{x + 60} {y + 90} L{x + 140} {y + 160} L{x + 60} {y + 230}" stroke="#58e08a" stroke-width="30" fill="none" stroke-linecap="round" stroke-linejoin="round"/>'
    s += rr(x + 180, y + 214, 150, 30, 6, "#58e08a") + "</g>"
    for i, width in enumerate((330, 220)):
        s += rr(x + 60, y + 290 + i * 46, width, 18, 9, "#9aa6b4", 'opacity=".55"')
    return obj(s)


def a_erp(C, col):
    s = rr(262, 210, 500, 600, 34, C.lin([(0, "#9a6a3a"), (1, "#5e3a1a")]), 'stroke="#3a220c" stroke-width="4"')
    s += rr(300, 268, 424, 504, 12, C.lin([(0, "#fffdf6"), (1, "#e9e5d8")]), 'stroke="#8a8270" stroke-width="3"')
    s += rr(412, 176, 200, 84, 22, chrome(C, False), 'stroke="#3e4248" stroke-width="4"') + circ(512, 204, 14, "#3e4248")
    for i, shade in enumerate(("#3f8a4c", "#3f8a4c", "#d08a2a")):
        yy = 320 + i * 72
        s += rr(332, yy, 46, 46, 10, C.lin([(0, light(shade, .25)), (1, dark(shade, .1))]), f'stroke="{dark(shade, .4)}" stroke-width="3"')
        s += f'<path d="M343 {yy + 23} L352 {yy + 33} L368 {yy + 12}" stroke="#fff" stroke-width="7" fill="none" stroke-linecap="round" stroke-linejoin="round"/>'
        s += rr(402, yy + 6, 270 - i * 40, 13, 6, "#5c574a", 'opacity=".8"') + rr(402, yy + 28, 180, 10, 5, "#5c574a", 'opacity=".45"')
    for i, height in enumerate((60, 100, 140, 180)):
        blue = C.lin([(0, "#7ab0ee"), (1, "#2a62b4")])
        s += rr(344 + i * 88, 746 - height, 60, height, 8, blue, 'stroke="#1c4280" stroke-width="3"')
    return obj(s)


def a_selftest(C, col):
    s = rr(330, 190, 364, 644, 58, C.lin([(0, "#5a6068"), (.06, "#2a2e34"), (1, "#0e1013")]), 'stroke="#050607" stroke-width="4"')
    s += rr(352, 220, 320, 584, 34, C.lin([(0, "#f7fbfc"), (1, "#d3e2e6")]))
    s += rr(464, 236, 96, 20, 10, "#15181c")
    for i in range(5):
        yy = 292 + i * 96
        shade = "#2f9a4c" if i != 3 else "#d0453a"
        s += circ(404, yy + 28, 26, C.lin([(0, light(shade, .3)), (1, dark(shade, .15))]), f'stroke="{dark(shade, .4)}" stroke-width="3"')
        mark = f"M392 {yy + 28} L401 {yy + 38} L418 {yy + 17}" if i != 3 else f"M394 {yy + 18} L414 {yy + 38} M414 {yy + 18} L394 {yy + 38}"
        s += f'<path d="{mark}" stroke="#fff" stroke-width="7" fill="none" stroke-linecap="round" stroke-linejoin="round"/>'
        s += rr(450, yy + 10, 190 - (i % 3) * 30, 14, 7, "#41525a", 'opacity=".85"') + rr(450, yy + 34, 120, 11, 5, "#41525a", 'opacity=".45"')
    s += P("M352 254 A34 34 0 0 1 386 220 H600 L380 804 A34 34 0 0 1 352 770 Z", "#fff", 'opacity=".12"')
    return obj(s)


ART = {k[2:]: v for k, v in globals().items() if k.startswith("a_")}


def build_svg(slug, color):
    C = Ctx()
    t = tile(C, color)
    art = ART[slug](C, color)
    return ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024" width="1024" height="1024">'
            f'<defs>{FILTERS}{"".join(C.defs)}</defs>{t}{art}</svg>\n')


def app_dirs(root):
    """slug -> the folder of the app, read from every <dir>/app.toml."""
    return {meta.slug: str(meta.path.parent) for meta in app_meta.load(root).values()}


def write_svgs(root):
    dirs = app_dirs(root)
    for slug, color in APPS:
        if slug not in dirs:
            sys.exit(f"app_icons: no app.toml has the slug {slug!r}")
        with open(os.path.join(dirs[slug], "icon.svg"), "w") as f:
            f.write(build_svg(slug, color))
    print(f"app_icons: {len(APPS)} icon.svg written")


# ---------------------------------------------------------------- PNG files
class IconError(RuntimeError):
    """An icon that cannot be made: no icon.svg, no renderer on this computer, or a picture that came out empty."""


def png_read(data):
    """(width, height, RGBA rows) of an 8 bit PNG that is not interlaced: what every renderer here writes."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise IconError("not a PNG")
    at, idat, head = 8, b"", None
    while at + 8 <= len(data):
        (size,), kind = struct.unpack(">I", data[at:at + 4]), data[at + 4:at + 8]
        body = data[at + 8:at + 8 + size]
        if kind == b"IHDR":
            head = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        at += 12 + size
    if head is None or head[2] != 8 or head[3] not in (2, 6) or head[6] or not (0 < head[0] <= 4096 and 0 < head[1] <= 8192):
        raise IconError(f"a PNG this script does not read: {head}")
    width, height, step = head[0], head[1], 4 if head[3] == 6 else 3
    raw, stride = zlib.decompress(idat), width * step
    rows, prev = [], bytes(stride)
    for y in range(height):
        mode, line = raw[y * (stride + 1)], bytearray(raw[y * (stride + 1) + 1:(y + 1) * (stride + 1)])
        if mode == 1:
            for i in range(step, stride):
                line[i] = (line[i] + line[i - step]) & 255
        elif mode == 2:
            line = bytearray((a + b) & 255 for a, b in zip(line, prev))
        elif mode == 3:
            for i in range(stride):
                line[i] = (line[i] + (((line[i - step] if i >= step else 0) + prev[i]) >> 1)) & 255
        elif mode == 4:
            for i in range(stride):
                a, b, c = (line[i - step] if i >= step else 0), prev[i], (prev[i - step] if i >= step else 0)
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        prev = bytes(line)
        rows.append(prev if step == 4 else b"".join(prev[i:i + 3] + b"\xff" for i in range(0, stride, 3)))
    return width, height, rows


def png_write(rows, alpha=True):
    """A PNG of RGBA rows; `alpha` False leaves the alpha out (the icon of an iOS app has none)."""
    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
    if not alpha:
        rows = [b"".join(r[i:i + 3] for i in range(0, len(r), 4)) for r in rows]
    width = len(rows[0]) // (4 if alpha else 3)
    lines, prev = [], bytes(len(rows[0]))
    for r in rows:
        lines.append(b"\2" + bytes((a - b) & 255 for a, b in zip(r, prev)))        # each row as the difference to the one above
        prev = r
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, len(rows), 8, 6 if alpha else 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(b"".join(lines), 9)) + chunk(b"IEND", b""))


def is_blank(rows):
    """Whether a picture shows nothing: less than a tenth of it is painted, or it has hardly a colour."""
    pixels = [r[i:i + 4] for r in rows for i in range(0, len(r), 4)]
    painted = [p for p in pixels if p[3] > 24]
    return len(painted) * 10 < len(pixels) or len(set(painted)) < 12


def fill_corners(rows):
    """The picture without its transparent corners: each takes the colour of the next painted pixel of its row (the system rounds the icon)."""
    out = []
    for r in rows:
        px = [r[i:i + 4] for i in range(0, len(r), 4)]
        solid = [i for i, p in enumerate(px) if p[3] > 250]
        if solid:
            first, last = min(solid[0] + 3, solid[-1]), max(solid[-1] - 3, solid[0])
            px = [px[first]] * first + px[first:last + 1] + [px[last]] * (len(px) - last - 1)
        out.append(px)
    whole = [i for i, px in enumerate(out) if px[0][3] > 250]
    if whole:
        out = [out[min(max(i, whole[0]), whole[-1])] if px[0][3] <= 250 else px for i, px in enumerate(out)]
    return [b"".join(p[:3] + b"\xff" for p in px) for px in out]


# The part of the drawing each system wants (a viewBox of the 1024 grid) and the sizes of it. `full`: the macOS grid with its margin.
# `tile`: the body to the edge, for systems without that margin. `bleed`: the body alone, no transparent corner (iOS rounds it).
# `layer`: the foreground of an Android adaptive icon, 108 units of which the middle 72 show the body.
VARIANTS = {
    "full": ("0 0 1024 1024", (16, 32, 64, 128, 256, 512, 1024)),
    "tile": ("88 88 848 848", (16, 20, 24, 32, 40, 48, 64, 72, 96, 128, 144, 192, 256, 512)),
    "bleed": ("100 100 824 824", (120, 152, 167, 180, 1024)),
    "layer": ("-106 -106 1236 1236", (108, 162, 216, 324, 432)),
}
VIEW_BOX = 'viewBox="0 0 1024 1024" width="1024" height="1024"'
ANDROID = {"mdpi": (48, 108), "hdpi": (72, 162), "xhdpi": (96, 216), "xxhdpi": (144, 324), "xxxhdpi": (192, 432)}
IOS = {"AppIcon60x60@2x.png": 120, "AppIcon60x60@3x.png": 180, "AppIcon76x76@2x.png": 152, "AppIcon83.5x83.5@2x.png": 167}
# The elements of an .icns and the pixels of each: 16, 32, 128, 256 and 512 points, at one and two pixels a point.
ICNS = ((b"icp4", 16), (b"icp5", 32), (b"ic07", 128), (b"ic08", 256), (b"ic09", 512), (b"ic10", 1024),
        (b"ic11", 32), (b"ic12", 64), (b"ic13", 256), (b"ic14", 512))
CHROME = ("google-chrome", "google-chrome-stable", "chromium", "chromium-browser", "chrome", "brave-browser",
          "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
          "C:/Program Files/Google/Chrome/Application/chrome.exe", "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe")
SHEET = 1120    # the width of the page a browser draws every size of one icon on


def runs(cmd):
    try:
        return subprocess.run(cmd, capture_output=True, timeout=60).returncode == 0
    except (OSError, subprocess.TimeoutExpired):
        return False


def view_of(svg, box):
    if VIEW_BOX not in svg:
        raise IconError(f"the icon does not have {VIEW_BOX}")
    return svg.replace(VIEW_BOX, f'viewBox="{box}" width="1024" height="1024"', 1)


def run_renderer(cmd, out):
    try:
        done = subprocess.run(cmd, capture_output=True, timeout=180)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise IconError(f"{cmd[0]}: {e}") from e
    if done.returncode or not os.path.isfile(out):
        raise IconError(f"{cmd[0]} drew no {os.path.basename(out)}: {done.stderr.decode('utf-8', 'replace').strip()[-300:]}")
    with open(out, "rb") as f:
        return f.read()


def by_file(cmd):
    """A renderer that is a program from one SVG to one PNG."""
    def render(svg, jobs, work):
        out = {}
        for variant, size in jobs:
            src, dst = os.path.join(work, f"{variant}.svg"), os.path.join(work, f"{variant}-{size}.png")
            with open(src, "w", encoding="utf-8") as f:
                f.write(view_of(svg, VARIANTS[variant][0]))
            out[variant, size] = run_renderer(cmd(src, dst, size), dst)
        return out
    return render


def by_browser(chrome):
    """A headless browser draws every size on ONE page (it starts in seconds, not in milliseconds); the sizes are cut out of the picture."""
    def render(svg, jobs, work):
        places, x, y, row = {}, 0, 0, 0
        for variant, size in sorted(jobs, key=lambda j: -j[1]):
            if x + size > SHEET:
                x, y, row = 0, y + row + 8, 0
            places[variant, size] = (x, y)
            x, row = x + size + 8, max(row, size)
        height = y + row
        for variant in {v for v, _ in jobs}:
            with open(os.path.join(work, f"{variant}.svg"), "w", encoding="utf-8") as f:
                f.write(view_of(svg, VARIANTS[variant][0]))
        page, dst = os.path.join(work, "page.html"), os.path.join(work, "sheet.png")
        with open(page, "w", encoding="utf-8") as f:
            f.write('<!DOCTYPE html><html><body style="margin:0;background:transparent">' + "".join(
                f'<img src="{v}.svg" width="{z}" height="{z}" style="position:absolute;left:{px}px;top:{py}px">'
                for (v, z), (px, py) in places.items()) + "</body></html>")
        data = run_renderer([chrome, "--headless", "--disable-gpu", "--hide-scrollbars", "--force-device-scale-factor=1",
                             f"--user-data-dir={work}/profile", "--no-first-run", "--default-background-color=00000000",
                             f"--window-size={SHEET},{height}", f"--screenshot={dst}", pathlib.Path(page).as_uri()], dst)
        width, tall, rows = png_read(data)
        if width != SHEET or tall < height:
            raise IconError(f"{os.path.basename(chrome)} drew {width}x{tall}, not {SHEET}x{height}")
        return {key: png_write([r[px * 4:(px + key[1]) * 4] for r in rows[py:py + key[1]]]) for key, (px, py) in places.items()}
    return render


def rasterizer():
    """(name, render) of the first SVG renderer that runs here: render(svg text, [(variant, size)], work folder) -> {(variant, size): PNG}."""
    if runs(["resvg", "--version"]):
        return "resvg", by_file(lambda src, dst, z: ["resvg", "-w", str(z), "-h", str(z), src, dst])
    if runs(["rsvg-convert", "--version"]):
        return "rsvg-convert", by_file(lambda src, dst, z: ["rsvg-convert", "-w", str(z), "-h", str(z), "-o", dst, src])
    for chrome in CHROME:
        path = shutil.which(chrome) or (chrome if os.path.isfile(chrome) else None)
        if path and (path.endswith(".exe") or runs([path, "--version"])):
            return os.path.basename(path), by_browser(path)
    if runs(["inkscape", "--version"]):
        return "inkscape", by_file(lambda src, dst, z: ["inkscape", "--export-type=png", f"--export-filename={dst}", "-w", str(z), "-h", str(z), src])
    raise IconError("no program that draws an SVG runs here: install resvg, rsvg-convert (librsvg2-bin), Chrome or Inkscape")


ALL_JOBS = tuple((variant, size) for variant, (_, sizes) in VARIANTS.items() for size in sizes)


def render(meta, jobs=ALL_JOBS, made=None, tool=None):
    """{(variant, size): PNG} of the icon.svg of an app. `made`: a folder that `app_icons.py build` wrote (a job without a renderer
    reads it). An icon that is missing, cannot be drawn or comes out empty is an IconError: no app is packed with a blank icon."""
    jobs = list(dict.fromkeys(jobs))
    if made:
        out = {}
        for variant, size in jobs:
            path = os.path.join(made, meta.slug, f"{variant}-{size}.png")
            if not os.path.isfile(path):
                raise IconError(f"{meta.package}: no {path} (app_icons.py build writes it)")
            with open(path, "rb") as f:
                out[variant, size] = f.read()
    else:
        path = os.path.join(meta.path.parent, "icon.svg")
        try:
            with open(path, encoding="utf-8") as f:
                svg = f.read()
        except OSError as e:
            raise IconError(f"{meta.package}: {path}: {e.strerror}") from e
        with tempfile.TemporaryDirectory(prefix="app-icon-") as work:
            out = (tool or rasterizer())[1](svg, jobs, work)
        for key in [k for k in jobs if k[0] == "bleed"]:
            out[key] = png_write(fill_corners(png_read(out[key])[2]), alpha=False)
    for variant, size in jobs:
        head = out[variant, size][:26]
        if head[:8] != b"\x89PNG\r\n\x1a\n" or struct.unpack(">II", head[16:24]) != (size, size):
            raise IconError(f"{meta.package}: the {variant} icon of {size} px is not {size}x{size}")
        if variant == "bleed" and head[25] != 2:
            raise IconError(f"{meta.package}: the {variant} icon of {size} px has an alpha channel, which iOS refuses")
    for variant in sorted({v for v, _ in jobs}):        # each variant is drawn from another part of the drawing: one of each is looked at
        smallest = min((j for j in jobs if j[0] == variant), key=lambda j: (j[1] < 32, j[1]))
        if is_blank(png_read(out[smallest])[2]):
            raise IconError(f"{meta.package}: the {variant} icon comes out empty")
    return out


def color_of(slug):
    return dict(APPS).get(slug, "#808080")


def icns(pngs):
    """The .icns of the `full` pictures."""
    body = b"".join(kind + struct.pack(">I", 8 + len(pngs["full", size])) + pngs["full", size] for kind, size in ICNS)
    return b"icns" + struct.pack(">I", 8 + len(body)) + body


ICO_SIZES = (16, 20, 24, 32, 40, 48, 64, 256)


def ico(pngs):
    """The .ico of the `tile` pictures."""
    at, heads, body = 6 + 16 * len(ICO_SIZES), b"", b""
    for size in ICO_SIZES:
        data = pngs["tile", size]
        heads += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), at + len(body))
        body += data
    return struct.pack("<HHH", 0, 1, len(ICO_SIZES)) + heads + body


JOBS = {
    "macos": tuple(("full", size) for size in sorted({size for _, size in ICNS})),
    "windows": tuple(("tile", size) for size in ICO_SIZES),
    "linux": tuple(("tile", size) for size in (16, 24, 32, 48, 64, 128, 256, 512)),
    "android": tuple(j for flat, layer in ANDROID.values() for j in (("tile", flat), ("layer", layer))),
    "ios": tuple(("bleed", size) for size in IOS.values()),
}


def icon_files(meta, system, made=None, tool=None):
    """{relative path: bytes} of the icon of an app for `system`, a key of JOBS."""
    pngs = render(meta, JOBS[system], made, tool)
    if system == "macos":
        return {"AppIcon.icns": icns(pngs)}
    if system == "windows":
        return {"app.ico": ico(pngs)}
    if system == "ios":
        return {name: pngs["bleed", size] for name, size in IOS.items()}
    if system == "linux":
        files = {f"share/icons/hicolor/{z}x{z}/apps/{meta.id}.png": pngs["tile", z] for _, z in JOBS["linux"]}
        svg = view_of((meta.path.parent / "icon.svg").read_text(encoding="utf-8"), VARIANTS["tile"][0])
        return {**files, f"share/icons/hicolor/scalable/apps/{meta.id}.svg": svg.encode("utf-8")}
    files = {}
    for density, (flat, layer) in ANDROID.items():
        files[f"mipmap-{density}/ic_launcher.png"] = pngs["tile", flat]
        files[f"mipmap-{density}/ic_launcher_layer.png"] = pngs["layer", layer]
    files["values/ic_launcher.xml"] = ('<?xml version="1.0" encoding="utf-8"?>\n<resources>\n    <color name="ic_launcher_back">'
                                       f'{color_of(meta.slug)}</color>\n</resources>\n').encode()
    files["mipmap-anydpi-v26/ic_launcher.xml"] = (
        b'<?xml version="1.0" encoding="utf-8"?>\n<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
        b'    <background android:drawable="@color/ic_launcher_back" />\n    <foreground android:drawable="@mipmap/ic_launcher_layer" />\n</adaptive-icon>\n')
    return files


def write_files(out, found):
    for rel, data in found.items():
        path = os.path.join(out, rel)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "wb") as f:
            f.write(data)


def build(out, packages, root):
    """Every picture of every app in <out>/<slug>/<variant>-<size>.png: one job draws them, the build jobs of all systems read them."""
    tool = rasterizer()
    metas = [app_meta.of(p, root) for p in packages] if packages else [m for m in app_meta.load(root).values() if m.id]
    for meta in metas:
        write_files(os.path.join(out, meta.slug), {f"{v}-{z}.png": data for (v, z), data in render(meta, tool=tool).items()})
        print(f"app_icons: {meta.package}: {len(ALL_JOBS)} pictures with {tool[0]}", flush=True)


WINDOW_ICON = ("full", 256)
DRAWN_FROM = b"icon.svg sha256"


def svg_sha256(folder):
    return hashlib.sha256((pathlib.Path(folder) / "icon.svg").read_bytes()).hexdigest()


def drawn_from(png):
    """The sha256 of the icon.svg an icon.png was drawn from, "" when it does not say."""
    found = re.search(rb"tEXt" + re.escape(DRAWN_FROM) + rb"\0([0-9a-f]{64})", png)
    return found.group(1).decode() if found else ""


def write_window_icons(packages, root):
    """<dir>/icon.png of every app: the picture, and a tEXt chunk that names the drawing it was made from."""
    tool = rasterizer()
    metas = [app_meta.of(p, root) for p in packages] if packages else [m for m in app_meta.load(root).values() if m.id]
    for meta in metas:
        rows = png_read(render(meta, [WINDOW_ICON], tool=tool)[WINDOW_ICON])[2]
        png = png_write(rows)
        body = b"tEXt" + DRAWN_FROM + b"\0" + svg_sha256(meta.path.parent).encode()
        chunk = struct.pack(">I", len(body) - 4) + body + struct.pack(">I", zlib.crc32(body))
        (meta.path.parent / "icon.png").write_bytes(png[:33] + chunk + png[33:])      # behind IHDR
        print(f"app_icons: {meta.dir}/icon.png with {tool[0]}", flush=True)


def write_pngs(out, sizes, root):
    os.makedirs(out, exist_ok=True)
    tool, metas = rasterizer(), {m.slug: m for m in app_meta.load(root).values()}
    unknown = [z for z in sizes if z not in VARIANTS["full"][1]]
    if unknown:
        raise IconError(f"sizes {unknown}: one of {list(VARIANTS['full'][1])}")
    for slug, color in APPS:
        for (_, z), data in render(metas[slug], [("full", z) for z in sizes], tool=tool).items():
            write_files(out, {f"{slug}-{z}.png": data})
    write_index(out, sizes, {slug: metas[slug].name() or slug for slug, _ in APPS})
    print(f"app_icons: {len(APPS) * len(sizes)} PNG written to {out} with {tool[0]}")


def write_index(out, sizes, names):
    big = max(sizes)
    css = """
body{margin:0;font:14px/1.4 -apple-system,BlinkMacSystemFont,"Helvetica Neue",sans-serif;background:#f3f1ec;color:#222}
h1{font-weight:600;margin:28px 32px 4px} h2{margin:36px 32px 12px;font-weight:600}
.grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(150px,1fr));gap:22px 12px;padding:8px 32px}
.cell{text-align:center} .cell img{width:128px;height:128px} .cell div{margin-top:4px;font-size:13px}
.dark{background:#1e1e20;color:#eee} .dark .cell div{color:#ddd}
.band{padding:10px 0 24px}
.sizes{display:flex;flex-direction:column;gap:6px;padding:0 32px}
.srow{display:flex;align-items:flex-end;gap:14px;padding:10px 12px;border-radius:10px}
.srow .nm{width:110px;font-size:13px}
.dock{margin:10px 32px;padding:10px 14px 6px;display:inline-flex;gap:6px;align-items:flex-end;border-radius:22px;
 background:rgba(255,255,255,.35);backdrop-filter:blur(20px);border:1px solid rgba(255,255,255,.5);box-shadow:0 10px 30px rgba(0,0,0,.25);flex-wrap:wrap;max-width:calc(100% - 92px)}
.dock img{width:58px;height:58px}
.desk{background:linear-gradient(160deg,#5b7fb8,#c98a6a 55%,#6a4a7a);padding:40px 0 30px}
.phone{width:412px;margin:10px 32px;padding:56px 22px 30px;border-radius:48px;background:linear-gradient(170deg,#2a4a6a,#7a4a6a 60%,#c98a4a);
 box-shadow:0 0 0 10px #111,0 20px 40px rgba(0,0,0,.4);display:grid;grid-template-columns:repeat(4,1fr);gap:22px 10px}
.phone .cell img{width:72px;height:72px} .phone .cell div{color:#fff;font-size:11.5px;text-shadow:0 1px 2px rgba(0,0,0,.6)}
"""
    def cells():
        return "".join(f'<div class="cell"><img src="{s}-{big}.png" alt=""><div>{n}</div></div>' for s, n in names.items())
    h = [f"<!DOCTYPE html><html lang=en><head><meta charset=utf-8><title>Azlin app icons</title><style>{css}</style></head><body>",
         "<h1>Azlin app icons</h1>",
         f'<h2>All apps, light</h2><div class="grid band">{cells()}</div>',
         f'<div class="dark band"><h2>All apps, dark</h2><div class="grid">{cells()}</div></div>',
         '<h2>Dock</h2><div class="desk"><div class="dock">' + "".join(f'<img src="{s}-{big}.png" title="{n}" alt="">' for s, n in names.items()) + "</div></div>",
         f'<h2>Phone home screen</h2><div class="phone">{cells()}</div>']
    for theme, bg in (("light", "#f3f1ec"), ("dark", "#1e1e20")):
        h.append(f'<div style="background:{bg};color:{"#eee" if theme == "dark" else "#222"};padding:4px 0 20px">'
                 f'<h2>Each size, {theme}</h2><div class="sizes">')
        for s, n in names.items():
            imgs = "".join(f'<img src="{s}-{z}.png" width="{z}" height="{z}" alt="">' for z in sorted(sizes, reverse=True) if z <= 256)
            h.append(f'<div class="srow"><span class="nm">{n}</span>{imgs}</div>')
        h.append("</div></div>")
    h.append("</body></html>")
    with open(os.path.join(out, "index.html"), "w") as f:
        f.write("\n".join(h))


def main(argv):
    try:
        if len(argv) >= 1 and argv[0] == "svg":
            write_svgs(os.path.abspath(argv[1]) if len(argv) > 1 else ROOT)
        elif len(argv) >= 2 and argv[0] == "png":
            sizes = [int(z) for z in argv[2].split(",")] if len(argv) > 2 else [1024, 512, 256, 64, 32, 16]
            write_pngs(os.path.abspath(argv[1]), sizes, os.path.abspath(argv[3]) if len(argv) > 3 else ROOT)
        elif len(argv) >= 2 and argv[0] == "build":
            build(os.path.abspath(argv[1]), argv[2:], ROOT)
        elif len(argv) >= 1 and argv[0] == "window":
            write_window_icons(argv[1:], ROOT)
        elif len(argv) == 4 and argv[0] == "files" and argv[1] in JOBS:
            write_files(argv[3], icon_files(app_meta.find(argv[2]), argv[1], os.environ.get("AZ_APP_ICONS") or None))
        else:
            sys.exit(__doc__)
    except (IconError, app_meta.MetaError) as e:
        sys.exit(f"app_icons: {e}")


if __name__ == "__main__":
    main(sys.argv[1:])
