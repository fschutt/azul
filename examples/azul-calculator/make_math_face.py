#!/usr/bin/env python3
"""Cut the math face of AzCalculator: the characters its keys, its typeset expression and its
numbers draw that neither of the faces azul bundles has.

Under flora the calculator is set in EB Garamond, whose bundled slice is Latin: it has the
minus, the multiplication and the division sign, the squares and cubes, but not the radical sign,
the cube root, pi, the arrows of the superscript minus, the subscripts, the erase key and a few
more. A text with one of them made the layout wait for the system's fonts before the first
frame. These characters are cut from DejaVu Sans into one small face the app registers
(`AppConfig::add_font`, family `AzCalc Math`) and a stylesheet names after EB Garamond.

Source: DejaVuSans.ttf of dejavu-fonts-ttf-2.37 (the SHA-256 is pinned below and checked before
anything is cut). Licence: Bitstream Vera and the public domain (the licence text sits next to
the face as fonts/LICENSE-DejaVu.txt, copied from the release). The family is renamed to
`AzCalc Math`, as the licence asks of a modified face.

Output: examples/azul-calculator/fonts/CalcMath-Regular.ttf, unhinted, no layout tables.

Needs fontTools (pip install fonttools). Run from the repo root:
python3 examples/azul-calculator/make_math_face.py <DejaVuSans.ttf>
"""

import hashlib
import os
import sys

from fontTools import subset
from fontTools.ttLib import TTFont

OUT = "examples/azul-calculator/fonts/CalcMath-Regular.ttf"
FAMILY = "AzCalc Math"

PINNED = "7da195a74c55bef988d0d48f9508bd5d849425c1770dba5d7bfc6ce9ed848954"

# What the calculator draws that EB Garamond's slice lacks (a test of the app keeps this list and the
# face in step with the characters of its keys).
CHARACTERS = [
    0x0393,  # Gamma: the gamma function's key in the graphing view
    0x03C0,  # pi
    0x066B,  # Arabic decimal separator
    0x202F,  # narrow no-break space: a group separator
    0x207B,  # superscript minus: sin-1
    0x2081,  # subscript one
    0x2082,  # subscript two: log2
    0x221A,  # square root
    0x221B,  # cube root
    0x22C5,  # dot operator
    0x232B,  # erase to the left: the backspace key
    0x25A1,  # white square: the empty place of a typeset expression
    0x2715,  # multiplication x: a close mark in the graphing view
]


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    raw = open(sys.argv[1], "rb").read()
    got = hashlib.sha256(raw).hexdigest()
    if got != PINNED:
        sys.exit(f"{sys.argv[1]}: sha256 {got}, pinned {PINNED} - not DejaVu Sans 2.37")
    options = subset.Options()
    options.layout_features = []
    options.hinting = False
    options.name_IDs = [1, 2, 3, 4, 6]
    options.notdef_outline = True
    options.recalc_timestamp = False
    font = TTFont(sys.argv[1], recalcTimestamp=False)
    subsetter = subset.Subsetter(options)
    subsetter.populate(unicodes=CHARACTERS)
    subsetter.subset(font)
    for record in font["name"].names:
        if record.nameID in (1, 16):
            record.string = FAMILY
        elif record.nameID == 4:
            record.string = FAMILY + " Regular"
        elif record.nameID == 6:
            record.string = FAMILY.replace(" ", "") + "-Regular"
    cmap = font.getBestCmap()
    missing = [hex(c) for c in CHARACTERS if c not in cmap]
    if missing:
        sys.exit(f"the face lacks {missing}")
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    font.save(OUT)
    print(f"{OUT}: {os.path.getsize(OUT)} B, {len(cmap)} characters")


main()
