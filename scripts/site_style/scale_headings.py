#!/usr/bin/env python3
"""scale_headings.py <factor> <css-file>...

Multiplies every font-size of a rule that names h1 to h6 by <factor>, in place (px, rem, em, vw values, also inside
clamp()). Used once for the capital headings of the new type of the site (factor 0.65: capitals are taller than the
lower case the old sizes were chosen for). Running it twice scales twice."""
import re
import sys

RULE = re.compile(r"([^{}]+)\{([^{}]*)\}")
HEADING = re.compile(r"(?<![\w-])h[1-6](?![\w-])")
FONT_SIZE = re.compile(r"(font-size\s*:\s*)([^;}]+)")
NUM = re.compile(r"(\d*\.?\d+)(px|rem|em|vw)\b")


def scale_value(v, k):
    return NUM.sub(lambda m: "%g%s" % (round(float(m.group(1)) * k, 3), m.group(2)), v)


def scale_headings(css, k):
    def rule(m):
        sel, body = m.group(1), m.group(2)
        if HEADING.search(re.sub(r"\[[^\]]*\]", "", sel)) and "font-size" in body:
            body = FONT_SIZE.sub(lambda f: f.group(1) + scale_value(f.group(2), k), body)
        return sel + "{" + body + "}"
    return RULE.sub(rule, css)


if __name__ == "__main__":
    k = float(sys.argv[1])
    for path in sys.argv[2:]:
        old = open(path, encoding="utf-8").read()
        new = scale_headings(old, k)
        open(path, "w", encoding="utf-8").write(new)
        print(path, "changed" if new != old else "unchanged")
