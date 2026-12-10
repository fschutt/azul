#!/usr/bin/env python3
"""tp.py FILE [TOPN]: per crate, the passes with the most time from `-Ztime-passes`, and the head of `-Zmacro-stats`."""
import re
import sys

path = sys.argv[1]
topn = int(sys.argv[2]) if len(sys.argv) > 2 else 12
cur = None
passes = {}
macro = {}
in_macro = None
for line in open(path, errors="replace"):
    line = line.rstrip("\n")
    m = re.match(r"### CRATE (\S+)", line)
    if m:
        cur = m.group(1)
        passes.setdefault(cur, [])
        macro.setdefault(cur, [])
        in_macro = None
        continue
    if cur is None:
        continue
    m = re.match(r"\s*time:\s+([0-9.]+);\s+rss:\s+\S+\s+->\s+\S+\s+\(\s*[^)]*\)\s+(.*)$", line)
    if m:
        passes[cur].append((float(m.group(1)), m.group(2).strip()))
        continue
    if "MACRO EXPANSION STATS" in line:
        in_macro = cur
        continue
    if in_macro and line.strip():
        if len(macro[in_macro]) < 14:
            macro[in_macro].append(line)
    elif in_macro and not line.strip() and len(macro[in_macro]) > 3:
        in_macro = None
for crate, ps in passes.items():
    if not ps:
        continue
    total = [t for t, n in ps if n == "total"]
    print("== %s: total %s s, %d passes" % (crate, "%.1f" % total[-1] if total else "?", len(ps)))
    for t, n in sorted(ps, key=lambda p: -p[0])[:topn]:
        print("  %7.2f s  %s" % (t, n))
    for l in macro.get(crate, [])[:10]:
        print("  | " + l[:150])
