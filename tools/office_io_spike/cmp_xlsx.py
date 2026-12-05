#!/usr/bin/env python3
"""cmp_xlsx.py <bin dir> <corpus dir> <out dir>: cell values of every corpus workbook against what each library wrote back (calamine reads both)."""
import os, subprocess, sys, concurrent.futures
BIN, CORPUS, OUT = sys.argv[1:4]
exe = os.path.join(BIN, "probe_calamine")
rt = os.path.join(OUT, "rt")
jobs = []
if os.path.exists(exe) and os.path.isdir(rt):
    d = os.path.join(CORPUS, "xlsx")
    for name in sorted(os.listdir(d)):
        for lib in ("ironcalc_xlsx", "umya_xlsx", "oxide_xlsx"):
            out = os.path.join(rt, f"{lib}__corpus__{name}")
            if os.path.exists(out):
                jobs.append((lib, name, os.path.join(d, name), out))
def one(job):
    lib, name, a, b = job
    try:
        r = subprocess.run([exe, "calamine_xlsx", "cmp", a, b], capture_output=True, timeout=60)
        line = r.stdout.decode("utf-8", "replace").strip().splitlines()
        line = line[0] if line else "CRASH"
    except subprocess.TimeoutExpired:
        line = "TIMEOUT"
    return f"{lib}\t{name}\t{line}"
with open(os.path.join(OUT, "cmp_xlsx.tsv"), "w") as f, concurrent.futures.ThreadPoolExecutor(4) as pool:
    f.write("lib\tfile\tresult\n")
    for line in pool.map(one, jobs):
        f.write(line + "\n")
