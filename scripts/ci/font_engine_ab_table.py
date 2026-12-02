#!/usr/bin/env python3
"""font_engine_ab_table.py <dir> <variant>...: the starts of scripts/ci/font_engine_ab.sh, one column for each variant.

<dir>/ab-<variant>/engine-<app>-<miss|hit>-<round>.txt are the output of one start each (AZ_STARTUP=1 AZ_PROFILE=cpu). A row is the
median over the rounds of one number of the first layout's CPU block (the spans, in ms), of the startup marks (the time since the
mark before it, in ms) or of the `fonts:cache` line; "-" where a start has none. The last column is the change from the first
variant to the last, in percent.
"""
import os
import re
import statistics
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import font_engine_table as table  # noqa: E402  (the parser of the CPU block and of the cache line)

FILE = re.compile(r"^engine-(.+)-(miss|hit)-(\d+)\.txt$")
MARK = re.compile(r"^\[startup\]\s+\d+\s+([\d.]+)\s+([\d.-]+)\s+(\S+)\s+(\S+)(?:\s+(.*))?$")
CACHE_WRITTEN = re.compile(r"(\d+(?:\.\d+)?) ms")

SPANS = [
    "font_requirements", "font_chain_resolve", "font_chain_resolve_stacks", "font_chain_build", "font_chain_prune",
    "font_chain_extend", "font_chain_extend_uncovered", "font_chain_extend_lookup", "font_chain_extend_consider",
    "font_load_missing", "text_shape_stage", "decode_glyph", "solver3_layout_document",
]
MARKS = [
    "app_create:system_style", "app_create:system_icons", "app_create:icon_font_decompressed", "app_create:icons_registered",
    "app_create:icons", "fonts:registry_created", "fonts:disk_cache_read", "fonts:scan_threads_spawned", "app_create:app_internal",
    "x11:new_done", "layout_begin", "layout_end",
]


def marks_of(path):
    """{mark name: ms since the mark before it} and the absolute time of `first_present` and the persist thread's duration."""
    deltas, at, persist = {}, {}, None
    with open(path, errors="replace") as handle:
        for line in handle:
            m = MARK.match(line)
            if not m:
                continue
            absolute, delta, _thread, name, detail = m.groups()
            if name not in deltas and delta != "-":
                deltas[name] = float(delta)
            at.setdefault(name, float(absolute))
            if name == "fonts:cache_written" and detail:
                found = CACHE_WRITTEN.findall(detail)
                if found:
                    persist = float(found[-1])
    return deltas, at, persist


def gather(directory, variant):
    """{(app, kind): [one dict of numbers for each start]}"""
    out = {}
    base = os.path.join(directory, f"ab-{variant}")
    if not os.path.isdir(base):
        return out
    for name in sorted(os.listdir(base)):
        m = FILE.match(name)
        if not m:
            continue
        path = os.path.join(base, name)
        spans, cache, total, _wait, _marks = table.parse(path)
        deltas, at, persist = marks_of(path)
        row = {f"span {k}": spans[k][1] for k in SPANS if k in spans}
        row.update({f"mark {k}": deltas[k] for k in MARKS if k in deltas})
        if cache:
            row["cache check"], row["cache load"] = cache[2], cache[3]
        if total is not None:
            row["first layout total"] = total
        if "first_present" in at:
            row["first_present at"] = at["first_present"]
        if persist is not None:
            row["cache persist thread"] = persist
        out.setdefault((m.group(1), m.group(2)), []).append(row)
    return out


def median(values):
    values = [v for v in values if v is not None]
    return statistics.median(values) if values else None


def main(argv):
    if len(argv) < 3:
        print(__doc__)
        return 2
    directory, variants = argv[1], argv[2:]
    data = {v: gather(directory, v) for v in variants}
    keys = sorted({k for v in variants for k in data[v]})
    if not keys:
        print("no starts in", directory)
        return 1
    for app, kind in keys:
        rounds = {v: len(data[v].get((app, kind), [])) for v in variants}
        print(f"\n### {app} {kind} (starts per variant: {', '.join(f'{v} {n}' for v, n in rounds.items())}; median ms)")
        names = []
        for v in variants:
            for row in data[v].get((app, kind), []):
                for name in row:
                    if name not in names:
                        names.append(name)
        order = {n: i for i, n in enumerate(
            [f"span {k}" for k in SPANS] + ["cache check", "cache load"] + [f"mark {k}" for k in MARKS]
            + ["cache persist thread", "first layout total", "first_present at"])}
        names.sort(key=lambda n: order.get(n, 999))
        print("| number | " + " | ".join(variants) + f" | {variants[0]} -> {variants[-1]} |")
        print("|---|" + "---|" * (len(variants) + 1))
        for name in names:
            meds = [median([r.get(name) for r in data[v].get((app, kind), [])]) for v in variants]
            if all(m is None for m in meds):
                continue
            cells = ["-" if m is None else f"{m:.1f}" for m in meds]
            first, last = meds[0], meds[-1]
            change = "-" if first in (None, 0) or last is None else f"{(last - first) / first * 100:+.0f} %"
            print(f"| {name} | " + " | ".join(cells) + f" | {change} |")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
