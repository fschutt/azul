#!/usr/bin/env python3
"""The tables of lanes.sh: hours of makespan by mode and network, and the chains that end the plan.

    python3 -I lanes_table.py <lanes.log> [floor]

Reads the LANES lines (and with `floor` the FLOOR lines) of the log of `lanes.sh`. Prints Markdown.
"""
import re
import sys

MODES = [
    ("off", "lanes off (every node as measured)"),
    ("lanes0", "lanes on, cache off"),
    ("lanes", "lanes on, cache 0.72 on the own machines (measured)"),
    ("hit55", "cache 0.55 (commits that change the engine)"),
    ("hit82", "cache 0.82 (median commit pair)"),
    ("fair", "both sides cached, 0.72 (the hosted runners too)"),
    ("fair55", "both sides cached, 0.55"),
    ("fair82", "both sides cached, 0.82"),
    ("r2", "speed ratio 2, cache 0.72"),
    ("r1.5", "speed ratio 1.5, cache 0.72"),
    ("r2-0", "speed ratio 2, cache off"),
    ("r1.5-0", "speed ratio 1.5, cache off"),
]
NETS = [("github", "hosted GitHub"), ("own1", "own 1"), ("own2", "own 2"), ("own4", "own 4"), ("own8", "own 8")]
MAC = [("own4m1", "own 4 + 1 Mac"), ("own4m2", "own 4 + 2 Macs"), ("own8m1", "own 8 + 1 Mac"), ("own8m2", "own 8 + 2 Macs")]


def read(path):
    rows = {}
    for line in open(path, errors="replace"):
        if not line.startswith("LANES "):
            continue
        parts = line.split(None, 4)
        run, net, mode = parts[1], parts[2], parts[3]
        fields = dict(re.findall(r"(\w+)=(-?\d+)", line))
        if "makespan_s" in fields:
            rows[(run, net, mode)] = {k: int(v) for k, v in fields.items()}
        elif "unrunnable" in line:
            rows[(run, net, mode)] = {}
    return rows


def hours(rows, key, run, net, mode):
    row = rows.get((run, net, mode))
    if row is None:
        return "-"
    if not row:
        return "?"
    if row.get("unrunnable", 0) or row.get("blocked", 0):
        return f"{row['unrunnable']} cannot run, {row['blocked']} wait"
    return f"{row['makespan_s'] / 3600:.2f}"


def table(rows, run, nets, modes):
    out = ["| mode | " + " | ".join(n[1] for n in nets) + " |", "|---|" + "---:|" * len(nets)]
    for mode, label in modes:
        cells = [hours(rows, "makespan_s", run, net, mode) for net, _ in nets]
        if all(c == "-" for c in cells):
            continue
        out.append(f"| {label} | " + " | ".join(cells) + " |")
    return "\n".join(out)


def main(argv):
    rows = read(argv[1])
    runs = sorted({k[0] for k in rows})
    for run in runs:
        print(f"### {run}\n")
        print(table(rows, run, NETS, MODES))
        print()
        mac = [n for n in MAC if any((run, n[0], m) in rows for m, _ in MODES)]
        if mac:
            print(table(rows, run, mac, [m for m in MODES if m[0] in ("lanes", "fair")]))
            print()
        own8 = {m: rows.get((run, "own8", m), {}).get("summed_s") for m, _ in MODES}
        print("Summed job time on own 8, hours: " + ", ".join(f"{m} {s / 3600:.1f}" for m, s in own8.items() if s))
        one = rows.get((run, "own8", "lanes"), {})
        if one:
            print(f"jobs {one.get('jobs')}, over the cap {one.get('over_cap_jobs')}, in the native lane {one.get('native_lane_jobs')}, compile unknown {one.get('compile_unknown')}, memory waits {one.get('memory_waits')}")
        print()
    if len(argv) > 2 and argv[2] == "floor":
        for line in open(argv[1], errors="replace"):
            if line.startswith("FLOOR "):
                print(line.rstrip("\n"))


main(sys.argv)
