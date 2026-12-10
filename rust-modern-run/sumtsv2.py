#!/usr/bin/env python3
"""sumtsv2.py FILE.tsv [TOPN]: like sumtsv.py, but counts DISTINCT sites (crate, file, line): `--all-targets` reports a site in the lib and in the lib test."""
import collections
import sys

path = sys.argv[1]
topn = int(sys.argv[2]) if len(sys.argv) > 2 else 30
sites = collections.defaultdict(set)
fix = collections.defaultdict(set)
crates = collections.defaultdict(lambda: collections.defaultdict(set))
allsites = set()
rows = 0
for line in open(path, errors="replace"):
    p = line.rstrip("\n").split("\t")
    if len(p) < 7:
        continue
    rows += 1
    lvl, code, crate, f, ln, app, msg = p[:7]
    key = (lvl, code or ("(no code) " + msg[:50]))
    s = (crate, f, ln)
    sites[key].add(s)
    allsites.add(s)
    crates[key][crate].add((f, ln))
    if app == "1":
        fix[key].add(s)
print("== %s: %d rows, %d distinct sites" % (path, rows, len(allsites)))
print("-- per lint (level, code): distinct sites, machine-applicable, top crates")
for key, ss in sorted(sites.items(), key=lambda kv: -len(kv[1]))[:topn]:
    top = ", ".join("%s %d" % (c, len(v)) for c, v in sorted(crates[key].items(), key=lambda kv: -len(kv[1]))[:4])
    print("%6d  %5d  %s %s   [%s]" % (len(ss), len(fix[key]), key[0], key[1], top))
