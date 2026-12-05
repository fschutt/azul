#!/usr/bin/env python3
"""run_probes.py <bin dir> <corpus dir> <hostile dir> <out dir> [--roundtrip]: run every probe binary over every file.

A probe binary is <bin dir>/probe_<feature>; the libs inside it are named in LIBS below. One TSV line per run.
A run ends as OK / ERR / PANIC (the probe's own line) or CRASH(signal) / TIMEOUT (nothing printed)."""
import concurrent.futures, os, resource, signal, subprocess, sys, threading, time

BIN, CORPUS, HOSTILE, OUT = sys.argv[1:5]
ROUNDTRIP = "--roundtrip" in sys.argv
TIMEOUT = 40
MEM = 4 << 30
LIBS = {  # feature: [(lib, format, ops)]
    "silurus": [("silurus_docx", "docx", ["read"]), ("silurus_xlsx", "xlsx", ["read"]), ("silurus_pptx", "pptx", ["read"])],
    "oxide": [("oxide_docx", "docx", ["read", "rt"]), ("oxide_xlsx", "xlsx", ["read", "rt"]), ("oxide_pptx", "pptx", ["read", "rt"])],
    "docxrs": [("docxrs_docx", "docx", ["read", "rt"])],
    "docxrust": [("docxrust_docx", "docx", ["read", "rt"])],
    "calamine": [("calamine_xlsx", "xlsx", ["read"])],
    "umya": [("umya_xlsx", "xlsx", ["read", "rt"])],
    "ironcalc": [("ironcalc_xlsx", "xlsx", ["read", "readfix", "rt"])],
    "azoffice": [("azoffice_docx", "docx", ["read"]), ("azoffice_pptx", "pptx", ["read"])],
    "ooxmlsdk": [("ooxmlsdk_docx", "docx", ["rt"]), ("ooxmlsdk_xlsx", "xlsx", ["rt"]), ("ooxmlsdk_pptx", "pptx", ["rt"])],
    "betteroffice": [("bo_docx", "docx", ["rt"]), ("bo_xlsx", "xlsx", ["rt"]), ("bo_pptx", "pptx", ["rt"])],
    "bo_pptx_parse": [("bo_pptx_parse", "pptx", ["rt"])],
}

def limits():
    resource.setrlimit(resource.RLIMIT_AS, (MEM, MEM))
    os.setsid()

def one(job):
    exe, lib, op, kind, fmt, path, out = job
    args = [exe, lib, op, path] + ([out] if out else [])
    t0 = time.time()
    p = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, preexec_fn=limits)
    timer = threading.Timer(TIMEOUT, lambda: os.killpg(p.pid, signal.SIGKILL))
    timer.start()
    try:
        _, status, ru = os.wait4(p.pid, 0)
        data = p.stdout.read().decode("utf-8", "replace").strip().splitlines()
    finally:
        timer.cancel()
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except Exception:
            pass
    wall = int((time.time() - t0) * 1000)
    line = next((l for l in data if l.split("\t", 1)[0] in ("OK", "ERR", "PANIC")), None)
    if line:
        parts = line.split("\t", 2)
        st, ms, info = parts[0], parts[1], parts[2] if len(parts) > 2 else ""
    elif wall >= TIMEOUT * 1000 - 500:
        st, ms, info = "TIMEOUT", str(wall), ""
    else:
        sig = os.WTERMSIG(status) if os.WIFSIGNALED(status) else os.WEXITSTATUS(status)
        st, ms, info = f"CRASH({sig})", str(wall), ""
    return "\t".join([lib, op, kind, fmt, os.path.basename(path), str(os.path.getsize(path)), st, ms, str(ru.ru_maxrss), info.replace("\t", " ")])

jobs = []
rtdir = os.path.join(OUT, "rt")
os.makedirs(rtdir, exist_ok=True)
for feature, libs in LIBS.items():
    exe = os.path.join(BIN, f"probe_{feature}")
    if not os.path.exists(exe):
        continue
    for lib, fmt, ops in libs:
        for kind, root in (("corpus", CORPUS), ("hostile", HOSTILE)):
            d = os.path.join(root, fmt)
            if not os.path.isdir(d):
                continue
            for name in sorted(os.listdir(d)):
                path = os.path.join(d, name)
                for op in ops:
                    out = None
                    if op == "rt":
                        if not ROUNDTRIP and kind == "hostile":
                            pass
                        out = os.path.join(rtdir, f"{lib}__{kind}__{name}")
                    jobs.append((exe, lib, op, kind, fmt, path, out))
print(f"{len(jobs)} runs", file=sys.stderr)
with open(os.path.join(OUT, "probes.tsv"), "w") as f, concurrent.futures.ThreadPoolExecutor(4) as pool:
    f.write("lib\top\tset\tformat\tfile\tbytes\tstatus\tms\tmaxrss_kb\tinfo\n")
    for i, line in enumerate(pool.map(one, jobs)):
        f.write(line + "\n")
        if i % 500 == 0:
            f.flush()
            print(f"{i}/{len(jobs)}", file=sys.stderr)
