#!/usr/bin/env python3
"""Pack the Calmet UI faces of this crate (the typeface of AzDrive's design).

Calmet UI is traced from the 1732 print of Augustin Calmet's "Commentaire
litteral" and made fit for a UI (composed umlauts, the long s mapped, a few
re-spaced punctuation marks, liga / dlig / ss01 / tnum). The two TrueType faces
are the design's own build; this script only checks they are the pinned build
(SHA-256 below) and brotli-compresses them at quality 11 into fonts/, like the
EB Garamond faces azul bundles. Their coverage needs no table: the engine reads
each registered face's cmap.

One character is taken out of that cmap: what the trace has for the bullet is a
speck on the baseline, so a password field showed next to nothing while somebody
typed. Without it the bullet is EB Garamond's.

Needs the program brotli. Run from the repo root:
python3 libs/fonts-calmet/make_fonts.py <dir with CalmetUI-Regular.ttf and
CalmetUI-Italic.ttf>
"""

import hashlib
import os
import struct
import subprocess
import sys

OUT = "libs/fonts-calmet/fonts"

PINNED = {
    "CalmetUI-Regular.ttf": "f0b2073d03df53aa30b099c5d55b3ec5bee1792c30ae33dae6ab059eba6eadac",
    "CalmetUI-Italic.ttf": "2d5579369275e7b56e4500a2973a68613f4b95975fd4ab200388cde6e8be2529",
}

# The characters the trace has only a speck for.
LEFT_OUT = [0x2022]


def cmap_without(cmap, left_out):
    """The cmap with its one format 4 table (named by both records) made again without `left_out`."""
    count = struct.unpack(">H", cmap[2:4])[0]
    records = [struct.unpack(">HHI", cmap[4 + 8 * i : 12 + 8 * i]) for i in range(count)]
    starts = {offset for _, _, offset in records}
    if len(starts) != 1:
        sys.exit(f"cmap: one shared table expected, found {len(starts)}")
    table = cmap[starts.pop() :]
    form, _, language, twice = struct.unpack(">HHHH", table[:8])
    if form != 4:
        sys.exit(f"cmap: format 4 expected, found {form}")
    n = twice // 2
    ends, firsts, deltas, ranges = (
        struct.unpack(f">{n}H", table[at : at + twice]) for at in (14, 16 + twice, 16 + 2 * twice, 16 + 3 * twice)
    )
    glyphs = {}
    for k in range(n):
        for code in range(firsts[k], min(ends[k], 0xFFFE) + 1):
            glyph = code
            if ranges[k]:
                at = 16 + 3 * twice + 2 * k + ranges[k] + 2 * (code - firsts[k])
                glyph = struct.unpack(">H", table[at : at + 2])[0]
                if glyph == 0:
                    continue
            glyphs[code] = (glyph + deltas[k]) & 0xFFFF
    for code in left_out:
        if not glyphs.pop(code, 0):
            sys.exit(f"cmap: U+{code:04X} is not there: a new build has it no more, take it out of LEFT_OUT")
    runs = []
    for code in sorted(glyphs):
        delta = (glyphs[code] - code) & 0xFFFF
        if runs and runs[-1][1] == code - 1 and runs[-1][2] == delta:
            runs[-1][1] = code
        else:
            runs.append([code, code, delta])
    runs.append([0xFFFF, 0xFFFF, 1])
    n = len(runs)
    power = 1 << (n.bit_length() - 1)
    head = struct.pack(">HHHHHHH", 4, 16 + 8 * n, language, 2 * n, 2 * power, power.bit_length() - 1, 2 * (n - power))
    column = lambda values: struct.pack(f">{n}H", *values)
    made = head + column(r[1] for r in runs) + b"\0\0" + column(r[0] for r in runs) + column(r[2] for r in runs) + column([0] * n)
    where = 4 + 8 * count
    return cmap[:4] + b"".join(struct.pack(">HHI", p, e, where) for p, e, _ in records) + made


def total(data):
    data += b"\0" * (-len(data) % 4)
    return sum(struct.unpack(f">{len(data) // 4}I", data)) & 0xFFFFFFFF


def font_without(raw, left_out):
    """The same TrueType file with `left_out` taken from its cmap."""
    count = struct.unpack(">H", raw[4:6])[0]
    tables = []
    for i in range(count):
        tag, _, offset, length = struct.unpack(">4sIII", raw[12 + 16 * i : 28 + 16 * i])
        data = raw[offset : offset + length]
        if tag == b"cmap":
            data = cmap_without(data, left_out)
        if tag == b"head":
            data = data[:8] + b"\0\0\0\0" + data[12:]
        tables.append((tag, data))
    at = 12 + 16 * count
    entries, body, sum_at = b"", b"", 0
    for tag, data in tables:
        if tag == b"head":
            sum_at = at + len(body) + 8
        entries += struct.pack(">4sIII", tag, total(data), at + len(body), len(data))
        body += data + b"\0" * (-len(data) % 4)
    font = raw[:12] + entries + body
    return font[:sum_at] + struct.pack(">I", (0xB1B0AFBA - total(font)) & 0xFFFFFFFF) + font[sum_at + 4 :]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    source = sys.argv[1]
    for name, want in PINNED.items():
        raw = open(os.path.join(source, name), "rb").read()
        got = hashlib.sha256(raw).hexdigest()
        if got != want:
            sys.exit(f"{name}: sha256 {got}, pinned {want} - a new build: pin it")
        packed = subprocess.run(["brotli", "-q", "11", "-w", "22", "-c"], input=font_without(raw, LEFT_OUT), capture_output=True, check=True).stdout
        out = os.path.join(OUT, name + ".br")
        open(out, "wb").write(packed)
        print(f"{out}: {len(raw)} B ttf -> {len(packed)} B br")


main()
