#!/usr/bin/env python3
"""The table of a measured build: crates by peak memory and by time.

    python3 -I measure_table.py <records.jsonl> [<records.jsonl> ...] <out folder>
        [--machine machine.json] [--mem mem.txt --phases phases.txt]

The records are the lines `AZCI_RUSTC_MEASURE=<file>` makes the compiler wrapper write: one per rustc call,
with `maxrss_kb`, `wall_ms`, `start_ms`, the crate, the profile, the `label` of the cargo command and the
files the call reads (`externs`). Writes `table.json` and `table.md` into the out folder.

For each label (one cargo command, as one job runs it):
  peak_concurrent_mb  the largest sum of the peaks of the calls that ran at the same moment: an upper bound
                      of what the build needed at once, since the peaks of two calls need not coincide
  mean_concurrent_mb  the same sum, averaged over the time of the build
  machine             with --mem and --phases: the memory the machine used during the command, from a sample every
                      two seconds (MemTotal minus MemAvailable, less the first sample of the command) and the largest
                      process seen in the samples
  critical path       the chain of calls, each reading the output of the one before, with the largest sum of
                      wall times: the time of the chain, which is longer than it needs to be where the machine
                      was busy
"""
import json
import os
import sys

GIB_KB = 1024 * 1024
THRESHOLDS_GIB = (1, 2, 3, 4, 6, 8)
TOP = 40
sys.setrecursionlimit(20000)


def node_id(record):
    return f"lib{record['crate']}{record.get('extra') or ''}"


def percentile(sorted_values, fraction):
    if not sorted_values:
        return None
    return sorted_values[min(len(sorted_values) - 1, int(len(sorted_values) * fraction))]


def sweep(records):
    """(peak, mean, elapsed seconds) of the sum of the peaks of the calls that overlap."""
    events = []
    for r in records:
        if r.get("maxrss_kb") is None:
            continue
        events.append((r["start_ms"], 1, r["maxrss_kb"]))
        events.append((r["start_ms"] + r["wall_ms"], 0, r["maxrss_kb"]))
    if not events:
        return None, None, 0.0
    events.sort()
    now, current, peak, area = events[0][0], 0, 0, 0
    first = now
    for at, is_start, kb in events:
        area += current * (at - now)
        now = at
        current += kb if is_start else -kb
        peak = max(peak, current)
    elapsed = max(1, now - first)
    return round(peak / 1024), round(area / elapsed / 1024), round(elapsed / 1000, 1)


def critical_path(records):
    nodes = {}
    for r in records:
        nodes[node_id(r)] = r
    best = {}

    def longest(name):
        if name in best:
            return best[name]
        best[name] = (0, [])  # a cycle cannot happen; this guards the recursion
        r = nodes[name]
        top = (0, [])
        for dep in r.get("externs") or []:
            if dep in nodes and dep != name:
                candidate = longest(dep)
                if candidate[0] > top[0]:
                    top = candidate
        best[name] = (top[0] + r["wall_ms"], top[1] + [name])
        return best[name]

    result = (0, [])
    for name in nodes:
        candidate = longest(name)
        if candidate[0] > result[0]:
            result = candidate
    return result


def row(r):
    return {
        "crate": r["crate"], "version": r.get("version"), "kind": r["kind"], "profile": r["profile"],
        "target": r.get("target") or None, "label": r.get("label"), "opt": r.get("opt"), "lto": r.get("lto") or None,
        "maxrss_mb": None if r.get("maxrss_kb") is None else round(r["maxrss_kb"] / 1024),
        "wall_s": round(r["wall_ms"] / 1000, 2),
    }


def phases_of(phases_file, mem_file):
    """label -> what the machine did in the window of the command: (start, end, exit code) from phases.txt, the samples
    from mem.txt: `<epoch> <MemTotal kB> <MemAvailable kB> <rss kB>:<name> ...` (the three largest processes)."""
    phases = {}
    for line in open(phases_file):
        parts = line.split()
        if len(parts) == 4:
            phases[parts[0]] = {"start": int(parts[1]), "end": int(parts[2]), "exit": int(parts[3])}
    samples = []
    for line in open(mem_file):
        parts = line.split()
        if len(parts) < 4 or not all(p.isdigit() for p in parts[:3]):
            continue
        top = []
        for item in parts[3:]:
            size, _, name = item.partition(":")
            if size.isdigit():
                top.append((int(size), name))
        samples.append((int(parts[0]), int(parts[1]) - int(parts[2]), top))
    for label, phase in phases.items():
        inside = [s for s in samples if phase["start"] <= s[0] <= phase["end"]]
        phase["elapsed_s"] = phase["end"] - phase["start"]
        phase["samples"] = len(inside)
        if not inside:
            continue
        base = inside[0][1]
        used = [s[1] - base for s in inside]
        phase["machine_peak_used_mb"] = round(max(used) / 1024)
        phase["machine_mean_used_mb"] = round(sum(used) / len(used) / 1024)
        biggest = max(((t[0][0], t[0][1]) for _, _, t in inside if t), default=None)
        if biggest:
            phase["largest_process_mb"] = round(biggest[0] / 1024)
            phase["largest_process"] = biggest[1]
        over4 = sum(1 for u in used if u > 4 * GIB_KB)
        phase["samples_over_4_gib"] = over4
    return phases


def main(argv):
    args = [a for a in argv[1:]]
    machine = None
    option = {}
    for name in ("--machine", "--mem", "--phases"):
        if name in args:
            at = args.index(name)
            option[name] = args[at + 1]
            del args[at:at + 2]
    if "--machine" in option:
        machine = json.load(open(option["--machine"]))
    phases = phases_of(option["--phases"], option["--mem"]) if "--phases" in option and "--mem" in option else {}
    out = args.pop()
    files = args
    records = []
    for path in files:
        for line in open(path):
            if line.strip():
                records.append(json.loads(line))
    os.makedirs(out, exist_ok=True)
    measured = [r for r in records if r.get("maxrss_kb") is not None]
    by_memory = sorted(measured, key=lambda r: r["maxrss_kb"], reverse=True)
    by_time = sorted(records, key=lambda r: r["wall_ms"], reverse=True)
    sizes = sorted(r["maxrss_kb"] for r in measured)
    over = {}
    for gib in THRESHOLDS_GIB:
        hits = [r for r in measured if r["maxrss_kb"] > gib * GIB_KB]
        over[f"over_{gib}_gib"] = {"calls": len(hits), "crates": sorted({f"{r['crate']} ({r['kind']}, {r['profile']})" for r in hits})[:60]}
    labels = {}
    for r in records:
        labels.setdefault(r.get("label") or "(none)", []).append(r)
    per_label = {}
    for name, rs in labels.items():
        peak, mean, elapsed = sweep(rs)
        total, chain = critical_path(rs)
        sized = [r["maxrss_kb"] for r in rs if r.get("maxrss_kb") is not None]
        per_label[name] = {
            "calls": len(rs), "elapsed_s": elapsed, "sum_wall_s": round(sum(r["wall_ms"] for r in rs) / 1000, 1),
            "largest_call_mb": round(max(sized) / 1024) if sized else None,
            "peak_concurrent_mb": peak, "mean_concurrent_mb": mean,
            "critical_path_s": round(total / 1000, 1), "critical_path_calls": len(chain),
            "critical_path_longest": [
                {"crate": nodes_r["crate"], "wall_s": round(nodes_r["wall_ms"] / 1000, 1),
                 "maxrss_mb": None if nodes_r.get("maxrss_kb") is None else round(nodes_r["maxrss_kb"] / 1024)}
                for nodes_r in sorted((r for r in rs if node_id(r) in set(chain)), key=lambda r: r["wall_ms"], reverse=True)[:8]
            ],
        }
    result = {
        "format": 1,
        "machine": machine,
        "records": len(records), "with_peak": len(measured),
        "failed_calls": sum(1 for r in records if r.get("exit")),
        "peak_mb": {
            "median": round(percentile(sizes, 0.5) / 1024) if sizes else None,
            "p90": round(percentile(sizes, 0.9) / 1024) if sizes else None,
            "p99": round(percentile(sizes, 0.99) / 1024) if sizes else None,
            "max": round(sizes[-1] / 1024) if sizes else None,
            "mean": round(sum(sizes) / len(sizes) / 1024) if sizes else None,
        },
        "over": over,
        "labels": per_label,
        "phases": phases,
        "by_memory": [row(r) for r in by_memory[:TOP]],
        "by_time": [row(r) for r in by_time[:TOP]],
    }
    with open(os.path.join(out, "table.json"), "w") as handle:
        json.dump(result, handle, indent=1)
    lines = [f"{len(records)} rustc calls, {len(measured)} with a peak, {result['failed_calls']} that exited with an error.\n"]
    if machine:
        lines.append(f"Machine: {machine.get('cpu_model')}, {machine.get('cores_logical')} cores, {machine.get('ram_mb')} MB, {machine.get('kernel')}.\n")
    p = result["peak_mb"]
    lines.append(f"Peak of a call (MB): median {p['median']}, mean {p['mean']}, p90 {p['p90']}, p99 {p['p99']}, max {p['max']}.\n")
    lines.append("| calls over | calls | crates (name, kind, profile) |\n|---|---:|---|")
    for gib in THRESHOLDS_GIB:
        o = over[f"over_{gib}_gib"]
        names = ", ".join(o["crates"][:6]) + (" ..." if len(o["crates"]) > 6 else "")
        lines.append(f"| {gib} GiB | {o['calls']} | {names} |")
    lines.append("\n| command (label) | calls | elapsed s | sum of wall s | largest call MB | concurrent peak MB (upper bound) | concurrent mean MB | critical path s (calls) |\n|---|---:|---:|---:|---:|---:|---:|---|")
    for name, v in sorted(per_label.items()):
        lines.append(f"| {name} | {v['calls']} | {v['elapsed_s']} | {v['sum_wall_s']} | {v['largest_call_mb']} | {v['peak_concurrent_mb']} | {v['mean_concurrent_mb']} | {v['critical_path_s']} ({v['critical_path_calls']}) |")
    if phases:
        lines.append("\n| command (label) | exit | elapsed s | machine memory peak MB | machine memory mean MB | largest process MB (name) | samples over 4 GiB |\n|---|---:|---:|---:|---:|---|---:|")
        for name, v in sorted(phases.items()):
            lines.append(f"| {name} | {v['exit']} | {v['elapsed_s']} | {v.get('machine_peak_used_mb')} | {v.get('machine_mean_used_mb')} | {v.get('largest_process_mb')} ({v.get('largest_process')}) | {v.get('samples_over_4_gib')} / {v['samples']} |")
    lines.append("\nThe longest calls of each critical path:\n")
    for name, v in sorted(per_label.items()):
        longest = ", ".join(f"{c['crate']} {c['wall_s']} s / {c['maxrss_mb']} MB" for c in v["critical_path_longest"][:5])
        lines.append(f"- {name}: {longest}")
    lines.append(f"\n| by peak memory: crate | kind | profile | command | MB | s |\n|---|---|---|---|---:|---:|")
    for r in result["by_memory"][:25]:
        lines.append(f"| {r['crate']} | {r['kind']} | {r['profile']} | {r['label']} | {r['maxrss_mb']} | {r['wall_s']} |")
    lines.append(f"\n| by time: crate | kind | profile | command | s | MB |\n|---|---|---|---|---:|---:|")
    for r in result["by_time"][:25]:
        lines.append(f"| {r['crate']} | {r['kind']} | {r['profile']} | {r['label']} | {r['wall_s']} | {r['maxrss_mb']} |")
    with open(os.path.join(out, "table.md"), "w") as handle:
        handle.write("\n".join(lines) + "\n")
    print("\n".join(lines[:14]))


main(sys.argv)
