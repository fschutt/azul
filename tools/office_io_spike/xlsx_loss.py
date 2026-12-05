#!/usr/bin/env python3
"""xlsx_loss.py <corpus dir> <out dir>: what an xlsx has before and after IronCalc (and umya, office_oxide) wrote it again.

For every corpus workbook that was written back, count the parts and the XML markers that matter: the output says which features a
round trip through the library drops."""
import collections, os, re, sys, zipfile

CORPUS, OUT = sys.argv[1:3]
rt = os.path.join(OUT, "rt")
MARKERS = {
    "formulas": rb"<f[ >]",
    "merged": rb"<mergeCell ",
    "condfmt": rb"<conditionalFormatting",
    "datavalid": rb"<dataValidation ",
    "hyperlinks": rb"<hyperlink ",
    "autofilter": rb"<autoFilter",
    "colwidths": rb"<col ",
    "frozen": rb"<pane ",
    "definednames": rb"<definedName ",
    "tables": rb"<tablePart ",
    "sheets": rb"<sheet ",
}
PARTS = {"charts": r"^xl/charts/chart\d+\.xml$", "drawings": r"^xl/drawings/drawing\d+\.xml$", "images": r"^xl/media/", "pivots": r"^xl/pivotTables/", "comments": r"^xl/(comments|threadedComments)", "tablesparts": r"^xl/tables/", "vba": r"^xl/vbaProject", "externals": r"^xl/externalLinks/"}

def inventory(path):
    inv = collections.Counter()
    try:
        z = zipfile.ZipFile(path)
        names = z.namelist()
        for k, rx in PARTS.items():
            inv[k] = sum(1 for n in names if re.search(rx, n))
        for n in names:
            if n.endswith(".xml") and (n.startswith("xl/worksheets/") or n == "xl/workbook.xml" or n == "xl/styles.xml"):
                data = z.read(n)
                if len(data) > 64 << 20:
                    continue
                for k, rx in MARKERS.items():
                    if (k == "sheets") != (n == "xl/workbook.xml") and k in ("sheets", "definednames"):
                        continue
                    inv[k] += len(re.findall(rx, data))
        inv["parts"] = len(names)
    except Exception as e:
        inv["error"] = 1
    return inv

libs = ("ironcalc_xlsx", "umya_xlsx", "oxide_xlsx")
tot = {lib: collections.Counter() for lib in libs}
kept = {lib: collections.Counter() for lib in libs}
files = collections.Counter()
d = os.path.join(CORPUS, "xlsx")
for name in sorted(os.listdir(d)):
    src = inventory(os.path.join(d, name))
    if src.get("error"):
        continue
    for lib in libs:
        out = os.path.join(rt, f"{lib}__corpus__{name}")
        if not os.path.exists(out):
            continue
        after = inventory(out)
        if after.get("error"):
            continue
        files[lib] += 1
        for k in list(MARKERS) + list(PARTS):
            if src[k]:
                tot[lib][k] += 1  # files that have the feature
                if after[k] >= src[k]:
                    kept[lib][k] += 1  # files where as many are written back
with open(os.path.join(OUT, "xlsx_loss.tsv"), "w") as f:
    f.write("lib\tfeature\tfiles_with\tfiles_kept_all\tpercent_kept\tfiles_compared\n")
    for lib in libs:
        for k in list(MARKERS) + list(PARTS):
            if tot[lib][k]:
                f.write(f"{lib}\t{k}\t{tot[lib][k]}\t{kept[lib][k]}\t{100 * kept[lib][k] // tot[lib][k]}\t{files[lib]}\n")
