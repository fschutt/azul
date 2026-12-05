#!/usr/bin/env python3
"""lo_checks.py <work dir> <out dir>: does LibreOffice open what the libraries wrote, and does the text survive?

1. every file in <out>/rt/ (corpus round trips) and <out>/samples/ is converted to PDF by LibreOffice (batches, one soffice each);
2. the source of each round trip is converted too; pdftotext counts the words of both; the ratio is the fidelity score.
The curated set is every n-th corpus file up to 1.5 MB, at most 60 per format."""
import os, re, subprocess, sys, collections

WORK, OUT = sys.argv[1:3]
rt = os.path.join(OUT, "rt")
samples = os.path.join(OUT, "samples")
pdfs = os.path.join(OUT, "pdf")
os.makedirs(pdfs, exist_ok=True)

def convert(files, sub):
    dest = os.path.join(pdfs, sub)
    os.makedirs(dest, exist_ok=True)
    files = [f for f in files if os.path.exists(f)]
    for i in range(0, len(files), 15):
        batch = files[i:i + 15]
        try:
            subprocess.run(["timeout", "420", "soffice", "--headless", "--norestore", "-env:UserInstallation=file:///tmp/lo_profile", "--convert-to", "pdf", "--outdir", dest] + batch,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=450)
        except Exception as e:
            print("soffice batch failed", e, file=sys.stderr)
    return dest

def words_pages(pdf):
    if not os.path.exists(pdf):
        return None, None
    try:
        t = subprocess.run(["pdftotext", "-q", pdf, "-"], capture_output=True, timeout=60).stdout.decode("utf-8", "replace")
        info = subprocess.run(["pdfinfo", pdf], capture_output=True, timeout=30).stdout.decode()
        m = re.search(r"Pages:\s+(\d+)", info)
        return len(t.split()), int(m.group(1)) if m else None
    except Exception:
        return None, None

# 1. curated sources
corpus = os.path.join(WORK, "corpus")
curated = []
for fmt in ("docx", "xlsx", "pptx"):
    d = os.path.join(corpus, fmt)
    names = [n for n in sorted(os.listdir(d)) if os.path.getsize(os.path.join(d, n)) <= 1_500_000] if os.path.isdir(d) else []
    stride = max(1, len(names) // 60)  # across all sources, not the first few
    names = names[::stride][:60]
    curated += [os.path.join(d, n) for n in names]
src_pdf = convert(curated, "src")

rows = []
rtfiles = sorted(os.listdir(rt)) if os.path.isdir(rt) else []
by_lib = collections.defaultdict(list)
for n in rtfiles:
    lib, kind, name = n.split("__", 2)
    if kind == "corpus" and any(name == os.path.basename(c) for c in curated):
        by_lib[lib].append(os.path.join(rt, n))
for lib, files in by_lib.items():
    dest = convert(files, f"rt_{lib}")
    for f in files:
        name = os.path.basename(f).split("__", 2)[2]
        base = os.path.splitext(os.path.basename(f))[0]
        sw, sp = words_pages(os.path.join(src_pdf, os.path.splitext(name)[0] + ".pdf"))
        ow, op = words_pages(os.path.join(dest, base + ".pdf"))
        rows.append((lib, name, sw, sp, ow, op))
with open(os.path.join(OUT, "fidelity.tsv"), "w") as fh:
    fh.write("lib\tfile\tsrc_words\tsrc_pages\tout_words\tout_pages\n")
    for r in rows:
        fh.write("\t".join("" if x is None else str(x) for x in r) + "\n")

# 2. samples written from scratch
sfiles = sorted(os.path.join(samples, n) for n in os.listdir(samples)) if os.path.isdir(samples) else []
convert(sfiles, "samples")
with open(os.path.join(OUT, "samples.tsv"), "w") as fh:
    fh.write("sample\tbytes\tpdf_words\tpdf_pages\tfound\n")
    for f in sfiles:
        base = os.path.splitext(os.path.basename(f))[0]
        pdf = os.path.join(pdfs, "samples", base + ".pdf")
        w, p = words_pages(pdf)
        text = ""
        if os.path.exists(pdf):
            text = subprocess.run(["pdftotext", "-q", pdf, "-"], capture_output=True).stdout.decode("utf-8", "replace")
        want = ["Quarterly", "review", "bold", "italic", "North", "Total"] if "xlsx" not in f else ["Region", "Sales", "North", "South", "Total", "1,234.50"]
        found = [x for x in want if x in text]
        fh.write(f"{os.path.basename(f)}\t{os.path.getsize(f)}\t{w}\t{p}\t{len(found)}/{len(want)}\n")
