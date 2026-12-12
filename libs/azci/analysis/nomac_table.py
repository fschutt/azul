#!/usr/bin/env python3
"""The tables of PLAN_ANALYSIS section 20 from the NOMAC lines of nomac.sh.

    python3 -I nomac_table.py nomac.txt > nomac.md

Every cell is "wall hours / machine hours": the end of the plan (makespan_s) and the sum of the seconds of
the placed jobs on the machines they ran on (summed_s). MODEL OUTPUT, not a measurement.
"""
import re
import sys

RATIOS = ["3.4", "2.5", "2.0", "1.5", "1.0"]
SHARES = [("0", "cache off"), ("0.72", "cache 0.72")]
OWN = [1, 2, 4, 8]


def read(path):
    rows = {}
    for line in open(path):
        if not line.startswith("NOMAC "):
            continue
        m = re.match(r"NOMAC (\S+) (\S+)(?: off)?(?: ratio=(\S+))?(?: cache=(\S+))? (jobs=.*)", line.strip())
        if not m:
            continue
        run, label, ratio, share, rest = m.groups()
        kv = dict(x.split("=") for x in rest.split())
        rows[(run, label, ratio, share)] = kv
    return rows


def cell(kv):
    return f"{int(kv['makespan_s']) / 3600:.1f} / {int(kv['summed_s']) / 3600:.1f}"


def main(path):
    rows = read(path)
    for run in sorted({k[0] for k in rows}, key=lambda r: (r == "master", r)):
        title = "workflow of master" if run == "master" else f"run {run}"
        get = lambda label, ratio=None, share=None: rows.get((run, label, ratio, share))
        print(f"### {title}\n")
        a, b = get("hosted-nomac"), get("hosted-mac")
        print("| hosted runners of GitHub, the speed they have | wall h / machine h | jobs placed | jobs left out |")
        print("|---|---:|---:|---:|")
        print(f"| with macOS (the model of section 1) | {cell(b)} | {b['placed']} of {b['jobs']} | {b['unrunnable']} |")
        print(f"| macOS set aside | {cell(a)} | {a['placed']} of {a['jobs']} | {a['unrunnable']} |")
        print()
        for share, name in SHARES:
            print(f"Own machines instead of the hosted Linux runners, macOS set aside, {name}. Rows: own machines (8 cores, speed of a")
            print("hosted core). Columns: how many times slower the wasm lane compiles than the native one.\n")
            print("| own machines | " + " | ".join(f"ratio {r}" for r in RATIOS) + " |")
            print("|---|" + "---:|" * len(RATIOS))
            for n in OWN:
                cells = [get(f"own{n}-nomac", r, share) for r in RATIOS]
                print(f"| {n} | " + " | ".join(cell(c) if c else "-" for c in cells) + " |")
            print()
        print("The same with the hosted macOS runners left in (ratio 3.4), to show what the filter changes:\n")
        print("| own machines | cache off | cache 0.72 |")
        print("|---|---:|---:|")
        for n in OWN:
            c0, c1 = get(f"own{n}-mac", "3.4", "0"), get(f"own{n}-mac", "3.4", "0.72")
            print(f"| {n} + hosted macOS | {cell(c0)} | {cell(c1)} |")
        print()
        k = get("own4-nomac", "3.4", "0")
        print(f"Left out of the own-machine cells: {k['unrunnable']} of {k['jobs']} jobs; "
              f"{k['native_lane_jobs']} jobs use the native lane, {k['over_cap_jobs']} are over the cap of the wasm lane.\n")


main(sys.argv[1])
