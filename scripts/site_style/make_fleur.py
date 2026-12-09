#!/usr/bin/env python3
"""make_fleur.py <out-dir> [flora.css]

The fleur-de-lis tile of the UI framework bands (the --fl-figure of flora.css, 10.5832 units, shown at 62 px) with the
same slight stamp as the brocade tiles of round 8: same light, shade, edge width and ink strength (env BODY_A, LIGHT_A,
SHADE_A, RIM like make_brocade.py). The stamp is drawn in px of the displayed tile, so the edge is as thin as on the
brocade (the brocade tile is 88 design units shown at 72 px). Nine copies sit inside the filter so the edges are seamless."""
import os
import re
import sys
import urllib.parse

out = sys.argv[1]
css = sys.argv[2] if len(sys.argv) > 2 else "v5-all/flora.css"
os.makedirs(out, exist_ok=True)
INK = "#c6b279"
BODY_A = os.environ.get("BODY_A", "0.10")
LIGHT_A = os.environ.get("LIGHT_A", "0.08")
SHADE_A = os.environ.get("SHADE_A", "0.10")
RIM_DESIGN = float(os.environ.get("RIM", "0.6"))          # in the units of an 88 unit tile shown at 72 px
SHOWN = 62.0                                              # px of the fleur tile on the band
rim = RIM_DESIGN * 72.0 / 88.0                            # px
blur = 0.35 * 72.0 / 88.0

t = open(css).read()
m = re.search(r'--fl-figure:\s*url\("(data:image/svg\+xml,.*?)"\);', t, re.S)
svg = urllib.parse.unquote(m.group(1).split(",", 1)[1])
vb = float(re.search(r"viewBox='0 0 ([0-9.]+) ", svg).group(1))
inner = re.search(r"<svg[^>]*>(.*)</svg>", svg, re.S).group(1)
k = SHOWN / vb
T = int(SHOWN)
flt = ('<filter id="st" filterUnits="userSpaceOnUse" x="%d" y="%d" width="%d" height="%d" color-interpolation-filters="sRGB">'
       '<feOffset in="SourceAlpha" dx="%.3f" dy="%.3f" result="down"/>'
       '<feOffset in="SourceAlpha" dx="-%.3f" dy="-%.3f" result="up"/>'
       '<feComposite in="SourceAlpha" in2="down" operator="out" result="tl"/>'
       '<feComposite in="SourceAlpha" in2="up" operator="out" result="br"/>'
       '<feFlood flood-color="#000" flood-opacity="%s"/><feComposite in2="tl" operator="in" result="shade0"/>'
       '<feGaussianBlur in="shade0" stdDeviation="%.3f" result="shade"/>'
       '<feFlood flood-color="#fff" flood-opacity="%s"/><feComposite in2="br" operator="in" result="light0"/>'
       '<feGaussianBlur in="light0" stdDeviation="%.3f" result="light"/>'
       '<feFlood flood-color="%s" flood-opacity="%s"/><feComposite in2="SourceAlpha" operator="in" result="body"/>'
       '<feMerge><feMergeNode in="body"/><feMergeNode in="shade"/><feMergeNode in="light"/></feMerge>'
       '</filter>') % (-T, -T, 3 * T, 3 * T, rim, rim, rim, rim, SHADE_A, blur, LIGHT_A, blur, INK, BODY_A)
cell = '<g id="cell" fill="#fff"><g transform="scale(%.5f)">%s</g></g>' % (k, inner)
uses = "".join('<use href="#cell" x="%d" y="%d"/>' % (i * T, j * T) for i in (-1, 0, 1) for j in (-1, 0, 1))
s = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 %d %d" width="%d" height="%d"><defs>%s%s</defs><g filter="url(#st)">%s</g></svg>\n'
     % (T, T, T, T, cell, flt, uses))
open(os.path.join(out, "fleur.svg"), "w").write(s)
print("fleur.svg", len(s), "rim px %.2f" % rim)
