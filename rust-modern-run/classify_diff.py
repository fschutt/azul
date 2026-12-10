#!/usr/bin/env python3
"""classify_diff.py PATCH: files and lines changed per crate and per kind of change in a `git diff`."""
import collections
import re
import sys

KINDS = [
    ("unsafe block added (unsafe_op_in_unsafe_fn, newly unsafe fn)", re.compile(r"\bunsafe\s*\{")),
    ("unsafe extern block", re.compile(r"\bunsafe\s+extern\b")),
    ("unsafe attribute (no_mangle, export_name, link_section)", re.compile(r"#\[unsafe\(")),
    ("r#gen (gen keyword)", re.compile(r"r#gen\b")),
    ("use<..> (precise capturing, impl Trait)", re.compile(r"\buse<")),
    ("expr_2021 (macro fragment)", re.compile(r"\bexpr_2021\b")),
    ("match rewrite (if let rescope)", re.compile(r"^\s*match\b")),
    ("ref / & in patterns (match ergonomics)", re.compile(r"\bref\b|^\s*&\w+")),
]

cur = None
per_file = collections.Counter()
add = collections.Counter()
rem = collections.Counter()
kinds = collections.Counter()
kinds_files = collections.defaultdict(set)
for line in open(sys.argv[1], errors="replace"):
    if line.startswith("diff --git "):
        cur = line.split(" b/", 1)[1].strip()
        per_file[cur] += 0
    elif cur and line.startswith("+") and not line.startswith("+++"):
        add[cur] += 1
        txt = line[1:]
        hit = False
        for name, rx in KINDS:
            if rx.search(txt):
                kinds[name] += 1
                kinds_files[name].add(cur)
                hit = True
                break
        if not hit:
            kinds["other added line"] += 1
    elif cur and line.startswith("-") and not line.startswith("---"):
        rem[cur] += 1


def crate(path):
    p = path.split("/")
    if p[0] == "examples" and len(p) > 1:
        return "examples/" + p[1]
    return p[0]


crate_files = collections.Counter()
crate_lines = collections.Counter()
for f in per_file:
    crate_files[crate(f)] += 1
    crate_lines[crate(f)] += add[f] + rem[f]
print("files changed: %d; lines added %d, removed %d" % (len(per_file), sum(add.values()), sum(rem.values())))
print("-- per crate: files, lines changed")
for c, n in crate_files.most_common(40):
    print("%5d files %7d lines  %s" % (n, crate_lines[c], c))
print("-- per kind (added lines, files)")
for name, n in kinds.most_common():
    print("%7d lines %5d files  %s" % (n, len(kinds_files[name]), name))
print("-- the 12 files with the most changed lines")
for f, _ in sorted(per_file.items(), key=lambda kv: -(add[kv[0]] + rem[kv[0]]))[:12]:
    print("%6d  %s" % (add[f] + rem[f], f))
