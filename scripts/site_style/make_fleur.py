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

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tilelib  # noqa: E402

out = sys.argv[1]
css = sys.argv[2] if len(sys.argv) > 2 else "v5-all/flora.css"
os.makedirs(out, exist_ok=True)
SHOWN = 62.0                                              # px of the fleur tile on the band

t = open(css).read()
m = re.search(r'--fl-figure:\s*url\("(data:image/svg\+xml,.*?)"\);', t, re.S)
svg = urllib.parse.unquote(m.group(1).split(",", 1)[1])
vb = float(re.search(r"viewBox='0 0 ([0-9.]+) ", svg).group(1))
inner = re.search(r"<svg[^>]*>(.*)</svg>", svg, re.S).group(1)
k = SHOWN / vb
T = int(SHOWN)
s = tilelib.tile_svg(T, T, "", '<g transform="scale(%.5f)">%s</g>' % (k, inner))
open(os.path.join(out, "fleur.svg"), "w").write(s)
print("fleur.svg", len(s), "rim px %.2f" % tilelib.RIM)
