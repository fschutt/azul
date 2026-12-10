#!/usr/bin/env python3
"""tail_classify.py FILE.tail.json [TOPN]: which destructors decide the `tail_expr_drop_order` sites.
Reads the JSON diagnostics of the lint (one per line, `cargo check --message-format=json`). The lint names the destructor in a span with the
label "invokes this custom destructor": its file says the type (library/core/src/cell.rs: Ref and RefMut; the sync mutex file: guards)."""
import collections
import json
import sys

path = sys.argv[1]
topn = int(sys.argv[2]) if len(sys.argv) > 2 else 20
sites = {}
dest = collections.Counter()
for line in open(path, errors="replace"):
    line = line.strip()
    if not line.startswith("{"):
        continue
    try:
        o = json.loads(line)
    except ValueError:
        continue
    msg = o.get("message") or {}
    if (msg.get("code") or {}).get("code") != "tail_expr_drop_order":
        continue
    prim = [s for s in msg.get("spans", []) if s.get("is_primary")]
    key = (prim[0]["file_name"], prim[0]["line_start"]) if prim else None
    if key is None or key in sites:
        continue
    kinds = set()
    for s in msg.get("spans", []):
        label = s.get("label") or ""
        if "destructor" in label:
            f = s["file_name"]
            if "/library/" in f or f.startswith("library/") or "/rustlib/" in f:
                f = "std:" + f.split("library/")[-1]
            else:
                f = "crate:" + f
            kinds.add(f)
    sites[key] = kinds
for key, kinds in sites.items():
    for k in kinds:
        dest[k] += 1
    if not kinds:
        dest["(no destructor span)"] += 1
print("tail_expr_drop_order: %d distinct sites" % len(sites))
for k, n in dest.most_common(topn):
    print("%6d  %s" % (n, k))
