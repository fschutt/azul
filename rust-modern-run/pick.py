#!/usr/bin/env python3
"""pick.py cargo-timing.html [N]: names of the N external (not workspace) crates with the longest compile unit, one line, space separated."""
import json
import re
import sys

html = open(sys.argv[1], errors="replace").read()
n = int(sys.argv[2]) if len(sys.argv) > 2 else 4
m = re.search(r"const UNIT_DATA = (\[.*?\]);\s*\n", html, re.S)
units = json.loads(m.group(1)) if m else []
skip = ("azul", "azlin", "az-", "webrender", "wr_azul", "swgl")
best = {}
for u in units:
    if u.get("mode", "") == "run-custom-build" or u["name"].startswith(skip):
        continue
    best[u["name"]] = max(best.get(u["name"], 0), u["duration"])
top = sorted(best.items(), key=lambda kv: -kv[1])[:n]
print(" ".join(k for k, _ in top))
sys.stderr.write("longest external units: " + ", ".join("%s %.1fs" % kv for kv in top) + "\n")
