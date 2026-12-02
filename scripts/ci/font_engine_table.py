#!/usr/bin/env python3
"""The font spans of the first layout of an app, from the output of its starts (AZ_PROFILE=cpu AZ_STARTUP=1).

    font_engine_table.py DIR

DIR holds `engine-<app>-<miss|hit>-<n>.txt`, the stderr of one start each. For each app and kind the table gives the median over
the starts of: the first layout's `[CPU]` spans that have to do with fonts (inclusive times, in ms: `font_requirements` holds
`font_chain_resolve` and `font_load_missing`), the `fonts:cache` mark (what the check and the load of the manifest cost) and the
first layout's total. Std only."""
import os
import re
import statistics
import sys

FILE = re.compile(r"^engine-(.+)-(miss|hit)-(\d+)\.txt$")
SPAN = re.compile(r"^\[CPU\] (\S+)\s+(\d+)\s+([\d.]+)\s+([\d.]+)\s+([\d.]+)\s+([\d.]+)\s*$")
CACHE = re.compile(r"fonts:cache\s+(\w+).*?(\d+) faces, check ([\d.]+) ms, load ([\d.]+) ms")
PHASES = re.compile(r"layout_phases.*?\[phases\] total ([\d.]+)ms")
WAIT = re.compile(r"fonts:first_layout_wait\s+(\S+)")
MARK = re.compile(r"^\[startup\]\s+\d+\s+([\d.]+)\s+[\d.-]+\s+\S+\s+(\S+)")

SPANS = ["font_requirements", "font_chain_resolve", "font_load_missing", "font_stack_build", "shape_text", "text_shape",
         "layout_document", "solver3_layout_document"]


def parse(path):
    """{span: (n, total_ms)} of the first [CPU] block, the cache mark and the layout total of one start."""
    spans, cache, total, wait, marks = {}, None, None, None, {}
    in_first = False
    seen_block = False
    with open(path, errors="replace") as handle:
        for line in handle:
            if line.startswith("[CPU] ==="):
                if seen_block:
                    in_first = False
                else:
                    seen_block = in_first = True
                continue
            m = SPAN.match(line)
            if m and in_first:
                spans[m.group(1)] = (int(m.group(2)), float(m.group(3)) / 1000.0)
                continue
            m = CACHE.search(line)
            if m and cache is None:
                cache = (m.group(1), int(m.group(2)), float(m.group(3)), float(m.group(4)))
            m = PHASES.search(line)
            if m and total is None:
                total = float(m.group(1))
            m = WAIT.search(line)
            if m and wait is None:
                wait = m.group(1)
            m = MARK.match(line)
            if m:
                marks.setdefault(m.group(2), float(m.group(1)))
    return spans, cache, total, wait, marks


def med(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def main(argv):
    directory = argv[1]
    groups = {}
    for name in sorted(os.listdir(directory)):
        m = FILE.match(name)
        if m:
            groups.setdefault((m.group(1), m.group(2)), []).append(parse(os.path.join(directory, name)))
    if not groups:
        print("no engine-*.txt files in", directory)
        return 1
    names = sorted({span for runs in groups.values() for spans, *_ in runs for span in spans})
    keep = [n for n in names if n in SPANS or "font" in n or "shape" in n or "glyph" in n or "load" in n]
    header = ["app", "kind", "n", "cache check ms", "cache load ms", "first layout total ms", "wait"] + [f"{k} ms" for k in keep]
    print("| " + " | ".join(header) + " |")
    print("|" + "---|" * len(header))
    for (app, kind), runs in sorted(groups.items()):
        cells = [app, kind, str(len(runs)),
                 fmt(med([c[2] for _, c, *_ in runs if c])), fmt(med([c[3] for _, c, *_ in runs if c])),
                 fmt(med([t for _, _, t, *_ in runs])), ",".join(sorted({w for *_, w, _ in runs if w})) or "-"]
        for span in keep:
            cells.append(fmt(med([spans[span][1] for spans, *_ in runs if span in spans])))
        print("| " + " | ".join(cells) + " |")
    return 0


def fmt(value):
    return "-" if value is None else f"{value:.1f}"


if __name__ == "__main__":
    sys.exit(main(sys.argv))
