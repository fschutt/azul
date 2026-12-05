#!/usr/bin/env python3
"""summarize.py <out dir>: the TSV files as markdown tables."""
import collections, csv, os, statistics, sys
OUT = sys.argv[1]

def rows(name):
    p = os.path.join(OUT, name)
    if not os.path.exists(p):
        return []
    with open(p, newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))

def table(head, body):
    out = ["| " + " | ".join(head) + " |", "|" + "|".join("---" for _ in head) + "|"]
    out += ["| " + " | ".join(str(c) for c in r) + " |" for r in body]
    return "\n".join(out)

print("# office-io spike: results\n")
print("## Build (release, thin LTO, opt-level s; binary = the probe with that one feature)\n")
b = rows("build.tsv")
base = next((int(r["binary_bytes"]) for r in b if r["feature"] == "base"), 0)
bc = next((int(r["unique_crates"]) for r in b if r["feature"] == "base"), 0)
print(table(["feature", "build s", "binary KiB", "added KiB", "crates", "added crates", "result"],
            [(r["feature"], r["build_s"], int(r["binary_bytes"]) // 1024, (int(r["binary_bytes"]) - base) // 1024 if int(r["binary_bytes"]) else 0, r["unique_crates"], int(r["unique_crates"]) - bc, r["result"]) for r in b]))

p = rows("probes.tsv")
print("\n## Reading and round trip on the real files (corpus) and on the hostile files\n")
agg = collections.defaultdict(lambda: collections.Counter())
ms = collections.defaultdict(list)
rss = collections.defaultdict(list)
for r in p:
    k = (r["lib"], r["op"], r["set"])
    agg[k][r["status"].split("(")[0]] += 1
    agg[k]["n"] += 1
    if r["status"] == "OK":
        ms[k].append(int(r["ms"]))
    rss[k].append(int(r["maxrss_kb"] or 0))
for kind in ("corpus", "hostile"):
    body = []
    for (lib, op, s), c in sorted(agg.items()):
        if s != kind:
            continue
        k = (lib, op, s)
        n = c["n"]
        med = int(statistics.median(ms[k])) if ms[k] else ""
        body.append((lib, op, n, c["OK"], c["ERR"], c["PANIC"], c["CRASH"], c["TIMEOUT"], f"{100 * c['OK'] // n}%", med, max(rss[k]) // 1024 if rss[k] else ""))
    print(f"### {kind}\n")
    print(table(["lib", "op", "files", "OK", "ERR", "PANIC", "CRASH", "TIMEOUT", "OK %", "median ms", "max RSS MiB"], body))
    print()

print("## Hostile files that crashed, timed out or panicked\n")
bad = [(r["lib"], r["op"], r["file"], r["status"], r["ms"], int(r["maxrss_kb"] or 0) // 1024) for r in p if r["set"] == "hostile" and (r["status"].startswith(("CRASH", "TIMEOUT", "PANIC")))]
print(table(["lib", "op", "file", "status", "ms", "RSS MiB"], bad[:120]) if bad else "none")

print("\n## Corpus files a library refused (ERR), first 6 messages per lib/op\n")
seen = collections.defaultdict(list)
for r in p:
    if r["set"] == "corpus" and r["status"] == "ERR" and len(seen[(r["lib"], r["op"])]) < 6:
        seen[(r["lib"], r["op"])].append((r["file"], r["info"][:110]))
for (lib, op), items in sorted(seen.items()):
    print(f"- {lib} {op}:")
    for f, i in items:
        print(f"  - {f}: {i}")

print("\n## Words that survive a round trip, as LibreOffice prints them (out words / source words)\n")
fid = rows("fidelity.tsv")
by = collections.defaultdict(list)
opened = collections.Counter()
total = collections.Counter()
for r in fid:
    total[r["lib"]] += 1
    if r["out_words"] != "":
        opened[r["lib"]] += 1
        if r["src_words"] not in ("", "0"):
            by[r["lib"]].append(min(2.0, int(r["out_words"]) / int(r["src_words"])))
print(table(["lib", "round trips", "LibreOffice opened", "median word ratio", "ratio >= 0.95", "ratio < 0.5"],
            [(lib, total[lib], opened[lib], f"{statistics.median(v):.2f}" if v else "", sum(1 for x in v if x >= 0.95), sum(1 for x in v if x < 0.5)) for lib, v in sorted(by.items())]))

print("\n## Samples written from scratch\n")
sm = rows("samples.tsv")
print(table(["sample", "bytes", "pdf words", "pdf pages", "expected words found"], [(r["sample"], r["bytes"], r["pdf_words"], r["pdf_pages"], r["found"]) for r in sm]) if sm else "none")

print("\n## Cell values after an xlsx round trip (calamine reads both files)\n")
cm = rows("cmp_xlsx.tsv")
agg = collections.defaultdict(lambda: [0, 0, 0, 0, 0, 0])
for r in cm:
    res = r["result"]
    if not res.startswith("OK"):
        agg[r["lib"]][5] += 1
        continue
    kv = dict(x.split("=") for x in res.split("\t")[-1].split() if "=" in x)
    a = agg[r["lib"]]
    a[0] += 1
    a[1] += int(kv.get("cells", 0))
    a[2] += int(kv.get("same", 0))
    a[3] += int(kv.get("formulas_a", 0))
    a[4] += int(kv.get("formulas_b", 0))
print(table(["lib", "files compared", "cells", "same value after", "formulas before", "formulas after", "could not compare"], [(k, *v) for k, v in sorted(agg.items())]))

print("\n## What a workbook keeps through each library (files that have the feature, files where all of it is written back)\n")
loss = rows("xlsx_loss.tsv")
print(table(["lib", "feature", "files with it", "files that keep all", "% kept"], [(r["lib"], r["feature"], r["files_with"], r["files_kept_all"], r["percent_kept"]) for r in loss]) if loss else "none")
