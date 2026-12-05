#!/usr/bin/env python3
"""Sum the -Ztime-passes lines that scripts/compile_time/rustc_wrap.sh saved, per crate and per pass.

    python3 scripts/compile_time/time_passes_report.py <dir of <crate>.<pid>.txt files> [--top 25]

rustc prints one `time: <seconds>; rss: ...<TAB><pass>` line per pass, a nested pass before its parent.
The phases below do not nest in each other, so their sum is close to `total`; what is left is `other`.
"""
import argparse
import collections
import glob
import os
import re

LINE = re.compile(r"^\s*time:\s+([0-9.]+);.*?\t(\S+)\s*$")
# non-overlapping phases of one rustc call, in the order they run
PHASES = [
    ("expand_crate", "parse + macro expansion"),
    ("resolve_crate", "name resolution"),
    ("type_check_crate", "type check (items, coherence, bodies)"),
    ("MIR_borrow_checking", "MIR build + borrow check"),
    ("monomorphization_collector_graph_walk", "mono item collection"),
    ("codegen_to_LLVM_IR", "MIR to LLVM IR (own thread)"),
    ("LLVM_passes", "LLVM passes, this crate"),
    ("LTO_passes", "LTO passes"),
    ("finish_ongoing_codegen", "wait for the LLVM threads"),
    ("run_linker", "linker"),
]


def read_file(path):
    passes = collections.defaultdict(float)
    for line in open(path, encoding="utf-8", errors="replace"):
        m = LINE.match(line)
        if m:
            passes[m.group(2)] += float(m.group(1))
    return passes


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dir")
    ap.add_argument("--top", type=int, default=25)
    a = ap.parse_args()

    per_crate = collections.defaultdict(lambda: collections.defaultdict(float))
    for f in glob.glob(os.path.join(a.dir, "*.txt")):
        crate = os.path.basename(f).rsplit(".", 2)[0]
        for k, v in read_file(f).items():
            per_crate[crate][k] += v

    tot = collections.defaultdict(float)
    for c in per_crate.values():
        for k, v in c.items():
            tot[k] += v
    print("all crates together (seconds of rustc time, summed over threads of the front end only):")
    total = tot.get("total", 0.0) or 1.0
    shown = 0.0
    for key, text in PHASES:
        if key in tot:
            shown += tot[key]
            print("  %9.1f  %4.1f %%  %-38s %s" % (tot[key], 100 * tot[key] / total, text, key))
    print("  %9.1f  %4.1f %%  %-38s %s" % (total - shown, 100 * (total - shown) / total, "other", "-"))
    print("  %9.1f          total over %d crates" % (total, len(per_crate)))

    print("\ncrates by `total`:")
    head = "  %8s " + " ".join("%7s" for _ in PHASES) + "  %s"
    print(head % (("total",) + tuple(k[:7] for k, _ in PHASES) + ("crate",)))
    for crate, c in sorted(per_crate.items(), key=lambda kv: -kv[1].get("total", 0.0))[: a.top]:
        cells = " ".join("%7.1f" % c.get(k, 0.0) for k, _ in PHASES)
        print("  %8.1f %s  %s" % (c.get("total", 0.0), cells, crate))


if __name__ == "__main__":
    main()
