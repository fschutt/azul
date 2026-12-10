#!/usr/bin/env python3
"""sumtsv.py FILE.tsv [TOPN]: summary of the diagnostics of jsonsum.py: per lint, per crate, per lint and crate."""
import collections
import sys

path = sys.argv[1]
topn = int(sys.argv[2]) if len(sys.argv) > 2 else 25
rows = []
for line in open(path):
    p = line.rstrip("\n").split("\t")
    if len(p) >= 7:
        rows.append(p)
print("== %s: %d diagnostics" % (path, len(rows)))
by_lint = collections.Counter()
by_lint_fix = collections.Counter()
by_crate = collections.Counter()
by_pair = collections.defaultdict(collections.Counter)
files = collections.defaultdict(set)
for lvl, code, crate, f, ln, app, msg in rows:
    key = (lvl, code or ("(no code) " + msg[:50]))
    by_lint[key] += 1
    by_lint_fix[key] += int(app)
    by_crate[crate] += 1
    by_pair[key][crate] += 1
    files[key].add(f)
print("-- per lint (level, code): sites, machine-applicable, files")
for key, n in by_lint.most_common(topn):
    top = ", ".join("%s %d" % (c, k) for c, k in by_pair[key].most_common(4))
    print("%6d  %5d  %4d  %s %s   [%s]" % (n, by_lint_fix[key], len(files[key]), key[0], key[1], top))
print("-- per crate: diagnostics")
for c, n in by_crate.most_common(topn):
    print("%6d  %s" % (n, c))
