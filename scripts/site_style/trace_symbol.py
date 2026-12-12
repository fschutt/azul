#!/usr/bin/env python3
"""trace_symbol.py <reference.png> <out.svg>

Traces the owner's symbol (a cross whose arms end in fleur-de-lis tips, a five-petal flower over its centre, a dot in the middle)
from a raster picture into ONE ink: the outline of the whole figure, the outlines of the petals and the ring round the dot as
thin cuts, written as one path with the even-odd rule. The path is the only thing make_cross.py reads (cross-symbol.svg), so the
owner can hand over a vector of his own and drop it in the same place. Needs numpy; the PNG is read by hand (8 bit, no Pillow).

How the picture is read: the blue ground is dark in the red channel, everything of the figure is bright there (white arms,
gold petals, red dot), so the red channel gives the outline. The petals have a darker gold edge: where that edge touches
the cross or another petal it becomes a cut (a line of the ground colour), where it touches the ground it stays part of the
outline. The figure is mirrored left to right, and the arms top to bottom outside the flower, so that the tips are equal.
The result is centred on the figure and scaled as the picture (about 230 units across); make_cross.py scales it.
"""
import struct
import sys
import zlib

import numpy as np


def read_png(path):
    """The RGB values (h, w, 3, uint8) of a non-interlaced 8 bit PNG."""
    d = open(path, "rb").read()
    assert d[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos, idat, plte = 8, b"", None
    while pos < len(d):
        n, = struct.unpack(">I", d[pos:pos + 4])
        typ, body = d[pos + 4:pos + 8], d[pos + 8:pos + 8 + n]
        pos += 12 + n
        if typ == b"IHDR":
            w, h, bit_depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif typ == b"PLTE":
            plte = np.frombuffer(body, np.uint8).reshape(-1, 3)
        elif typ == b"IDAT":
            idat += body
    assert bit_depth == 8 and interlace == 0, "only 8 bit, not interlaced"
    ch = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]
    raw = zlib.decompress(idat)
    stride = w * ch
    rows, prev, p = [], np.zeros(stride, np.int32), 0
    for _ in range(h):
        kind = raw[p]
        line = np.frombuffer(raw[p + 1:p + 1 + stride], np.uint8).astype(np.int32)
        p += 1 + stride
        cur = np.zeros(stride, np.int32)
        if kind == 0:
            cur = line
        elif kind == 2:
            cur = (line + prev) & 255
        else:
            for i in range(stride):
                a = cur[i - ch] if i >= ch else 0
                b = prev[i]
                c = prev[i - ch] if i >= ch else 0
                if kind == 1:
                    pred = a
                elif kind == 3:
                    pred = (a + b) >> 1
                else:
                    pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                    pred = a if (pa <= pb and pa <= pc) else (b if pb <= pc else c)
                cur[i] = (line[i] + pred) & 255
        rows.append(cur)
        prev = cur
    img = np.array(rows).reshape(h, w, ch)
    if ctype == 3:
        img = plte[img[:, :, 0]]
    elif ctype in (0, 4):
        img = np.repeat(img[:, :, :1], 3, axis=2)
    return img[:, :, :3].astype(np.uint8)


# ------------------------------------------------------------------------------------------------ small image helpers
def sample(F, xs, ys):
    """Bilinear samples of F at (xs, ys) (arrays); outside the picture the value of the border."""
    h, w = F.shape
    xs = np.clip(xs, 0, w - 1.001)
    ys = np.clip(ys, 0, h - 1.001)
    x0, y0 = np.floor(xs).astype(int), np.floor(ys).astype(int)
    fx, fy = xs - x0, ys - y0
    return (F[y0, x0] * (1 - fx) * (1 - fy) + F[y0, x0 + 1] * fx * (1 - fy)
            + F[y0 + 1, x0] * (1 - fx) * fy + F[y0 + 1, x0 + 1] * fx * fy)


def blur(F, sigma):
    r = int(3 * sigma) + 1
    k = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma) ** 2)
    k /= k.sum()
    P = np.pad(F, r, mode="edge")
    P = np.apply_along_axis(lambda v: np.convolve(v, k, mode="valid"), 1, P)
    P = np.apply_along_axis(lambda v: np.convolve(v, k, mode="valid"), 0, P)
    return P


def dilate(M, r):
    out = M.copy()
    h, w = M.shape
    P = np.pad(M, r)
    for dy in range(-r, r + 1):
        for dx in range(-r, r + 1):
            if dx * dx + dy * dy <= r * r:
                out |= P[r + dy:r + dy + h, r + dx:r + dx + w]
    return out


# ------------------------------------------------------------------------------------------------ marching squares
def contours(F, level=0.5):
    """Closed loops (lists of (x, y)) of the level set of F, linear on the edges. F is padded by the caller with the outside."""
    h, w = F.shape
    inside = F >= level

    def cross(key):
        kind, y, x = key
        if kind == "h":
            a, b = F[y, x], F[y, x + 1]
            return (x + (level - a) / (b - a), float(y))
        a, b = F[y, x], F[y + 1, x]
        return (float(x), y + (level - a) / (b - a))

    table = {1: [("l", "t")], 2: [("t", "r")], 3: [("l", "r")], 4: [("r", "b")], 6: [("t", "b")], 7: [("l", "b")],
             8: [("l", "b")], 9: [("t", "b")], 11: [("r", "b")], 12: [("l", "r")], 13: [("t", "r")], 14: [("l", "t")]}
    nxt = {}
    for y in range(h - 1):
        for x in range(w - 1):
            code = (int(inside[y, x]) | int(inside[y, x + 1]) << 1 | int(inside[y + 1, x + 1]) << 2
                    | int(inside[y + 1, x]) << 3)
            if code in (0, 15):
                continue
            if code in (5, 10):
                centre = (F[y, x] + F[y, x + 1] + F[y + 1, x] + F[y + 1, x + 1]) / 4 >= level
                if code == 5:
                    pairs = [("t", "r"), ("l", "b")] if centre else [("l", "t"), ("r", "b")]
                else:
                    pairs = [("l", "t"), ("r", "b")] if centre else [("t", "r"), ("l", "b")]
            else:
                pairs = table[code]
            keys = {"t": ("h", y, x), "b": ("h", y + 1, x), "l": ("v", y, x), "r": ("v", y, x + 1)}
            for a, b in pairs:
                ka, kb = keys[a], keys[b]
                nxt.setdefault(ka, []).append(kb)
                nxt.setdefault(kb, []).append(ka)
    seen, loops = set(), []
    for start in list(nxt):
        if start in seen:
            continue
        loop, prev, cur = [], None, start
        while cur not in seen:
            seen.add(cur)
            loop.append(cross(cur))
            options = [k for k in nxt[cur] if k != prev] or nxt[cur]
            nxt_key = next((k for k in options if k not in seen), None)
            if nxt_key is None:
                break
            prev, cur = cur, nxt_key
        loops.append(loop)
    return loops


def resample(loop, step=1.0):
    p = np.array(loop + [loop[0]])
    seg = np.hypot(*(p[1:] - p[:-1]).T)
    s = np.concatenate([[0], np.cumsum(seg)])
    n = max(8, int(s[-1] / step))
    t = np.linspace(0, s[-1], n, endpoint=False)
    return np.stack([np.interp(t, s, p[:, 0]), np.interp(t, s, p[:, 1])], axis=1)


def smooth_loop(p, sigma):
    n = len(p)
    r = min(int(3 * sigma) + 1, n // 2 - 1)
    k = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma) ** 2)
    k /= k.sum()
    out = np.zeros_like(p)
    for c in range(2):
        v = np.concatenate([p[-r:, c], p[:, c], p[:r, c]])
        out[:, c] = np.convolve(v, k, mode="valid")
    return out


def simplify(p, tol):
    """Douglas-Peucker on a closed loop."""
    def dp(a, b, pts):
        if b <= a + 1:
            return [a]
        (x0, y0), (x1, y1) = pts[a], pts[b]
        dx, dy = x1 - x0, y1 - y0
        d = np.hypot(dx, dy) or 1e-9
        seg = pts[a + 1:b]
        dist = np.abs(dx * (seg[:, 1] - y0) - dy * (seg[:, 0] - x0)) / d
        i = int(np.argmax(dist))
        if dist[i] > tol:
            return dp(a, a + 1 + i, pts) + dp(a + 1 + i, b, pts)
        return [a]
    far = int(np.argmax(np.hypot(*(p - p[0]).T)))
    pts = np.concatenate([p, p[:1]])
    keep = dp(0, far, pts) + dp(far, len(p), pts)
    return p[sorted(set(keep))]


def area(p):
    x, y = p[:, 0], p[:, 1]
    return 0.5 * (np.dot(x, np.roll(y, -1)) - np.dot(y, np.roll(x, -1)))


# ------------------------------------------------------------------------------------------------ the symbol
def trace(png, cut_px=5):
    im = read_png(png).astype(float)
    h, w, _ = im.shape
    R, G, B = im[..., 0], im[..., 1], im[..., 2]
    yy, xx = np.mgrid[0:h, 0:w].astype(float)

    # the axes of the figure, found from the outline itself (the arms are mirrored)
    sil = R > 100
    ys, xs = np.nonzero(sil)

    def mirror_cost(c, axis):
        if axis == 0:
            idx = np.round(2 * c - np.arange(w)).astype(int)
            ok = (idx >= 0) & (idx < w)
            return ((sil != sil[:, np.clip(idx, 0, w - 1)]) & ok[None, :]).sum()
        idx = np.round(2 * c - np.arange(h)).astype(int)
        ok = (idx >= 0) & (idx < h)
        return ((sil != sil[np.clip(idx, 0, h - 1), :]) & ok[:, None] & (np.hypot(xx - 141, yy - c) > 80)).sum()
    mx, my = (xs.min() + xs.max()) / 2, (ys.min() + ys.max()) / 2
    cx = min(np.arange(mx - 4, mx + 4, 0.25), key=lambda c: mirror_cost(c, 0))
    cy = min(np.arange(my - 4, my + 4, 0.25), key=lambda c: mirror_cost(c, 1))

    soft = np.clip((R - 100) / 50 + 0.5, 0, 1)
    # mirrored left to right everywhere, top to bottom outside the flower (radius ~75 round the centre)
    soft = 0.5 * (soft + sample(soft, 2 * cx - xx, yy))
    ring = np.clip((np.hypot(xx - cx, yy - cy) - 75) / 15, 0, 1)
    soft = (1 - ring) * soft + ring * 0.5 * (soft + sample(soft, xx, 2 * cy - yy))

    # the cuts: the darker gold edge of the petals, where it does not touch the ground
    luma = 0.3 * R + 0.59 * G + 0.11 * B
    edge = (R - B > 30) & (G > 100) & (luma < 205)
    ground = (B - R) > 100
    cut = edge & ~dilate(ground, 3)
    cut = 0.5 * (cut + cut[:, np.clip(np.round(2 * cx - np.arange(w)).astype(int), 0, w - 1)])
    cut = dilate(cut > 0.25, max(1, int(round(cut_px / 2 - 1))))
    cutf = blur(cut.astype(float), 0.7)
    F = np.minimum(soft, 1 - np.clip(cutf * 1.6, 0, 1))
    F = np.pad(F, 2)
    loops = []
    for lp in contours(F, 0.5):
        if len(lp) < 12:
            continue
        p = resample([(x - 2, y - 2) for x, y in lp], 1.0)
        p = smooth_loop(p, 1.4)
        p = simplify(p, 0.3)
        if abs(area(p)) < 8:
            continue
        loops.append(p - np.array([cx, cy]))
    return loops, (cx, cy)


def write_svg(loops, out):
    allp = np.concatenate(loops)
    x0, y0, x1, y1 = allp[:, 0].min(), allp[:, 1].min(), allp[:, 0].max(), allp[:, 1].max()
    d = ""
    for p in sorted(loops, key=lambda q: -abs(area(q))):
        d += "M" + "L".join("%.1f,%.1f" % (a, b) for a, b in p) + "Z"
    svg = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="%.1f %.1f %.1f %.1f"><path fill-rule="evenodd" d="%s"/></svg>\n'
           % (x0, y0, x1 - x0, y1 - y0, d))
    open(out, "w").write(svg)
    return len(svg), len(loops), sum(len(p) for p in loops)


if __name__ == "__main__":
    loops, centre = trace(sys.argv[1])
    print("centre", centre, "bytes %d, loops %d, points %d" % write_svg(loops, sys.argv[2]))
