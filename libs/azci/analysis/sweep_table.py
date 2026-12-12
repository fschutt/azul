#!/usr/bin/env python3
"""The table of a flag sweep: flag -> peak memory -> wall time -> size, for azul_layout and azul.

    python3 -I sweep_table.py <records.jsonl> <sizes.tsv> <passes folder> <out folder> [--machine machine.json]

records.jsonl   one line per compiler call (AZCI_RUSTC_MEASURE), the label is the variant
sizes.tsv       per variant: name, flags, environment, size of the azul_layout rlib, of libazul.so, of libazul.rlib, exit code
passes folder   per variant a folder with the messages of the compiles that got -Ztime-passes (`<crate>.<pid>.stderr`)

Writes table.json and table.md into the out folder. A size is in MB (10^6 bytes), a peak in MB (KB / 1024, as measure_table.py).
"""
import json
import os
import re
import sys

CRATES = ("azul_layout", "azul")
GIB_MB = 4096
TOP_PASSES = 8
# the passes that say where the memory goes, in the order of a compile
TIMELINE = ("expand_crate", "resolve_crate", "type_check_crate", "MIR_borrow_checking", "monomorphization_collector_graph_walk",
            "generate_crate_metadata", "codegen_to_LLVM_IR", "LLVM_passes", "link_crate", "total")
# `time: 1.234; rss: 100MB -> 200MB (+100MB)	pass` (newer compilers) or `time: 1.234; rss: 200MB	pass` (older)
PASS = re.compile(r"time:\s*([0-9.]+)s?;\s*rss:\s*(\d+)\s*MB(?:\s*->\s*(\d+)\s*MB\s*\(\s*([+-]?\d+)\s*MB\s*\))?\s*(.*)")


def read_records(path):
    rows = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if line:
                try:
                    rows.append(json.loads(line))
                except ValueError:
                    pass
    return rows


def read_sizes(path):
    rows = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            parts = line.rstrip("\n").split("\t")
            if len(parts) < 7:
                continue
            name, flags, env, layout, so, rlib, code = parts[:7]
            rows[name] = {"flags": flags, "env": env, "layout_rlib_bytes": int(layout or 0), "so_bytes": int(so or 0),
                          "azul_rlib_bytes": int(rlib or 0), "exit": int(code or 0)}
    return rows


def call_of(records, label, crate):
    found = [r for r in records if r.get("label") == label and r.get("crate") == crate and r.get("kind") in ("lib", "cdylib,rlib")]
    return found[-1] if found else None


def mb(kb):
    return None if kb is None else round(kb / 1024)


def phases(folder, label):
    """The passes of each crate of a variant: the one that ends with the most memory, and the ones that add the most.

    A crate can have several files (a compile of the same crate name in the variant, or a file a restored cache left from an
    earlier run). The file that is complete (ends with the pass `total`) and newest is the one read.
    """
    result = {}
    base = os.path.join(folder, label)
    if not os.path.isdir(base):
        return result
    best = {}
    for name in sorted(os.listdir(base)):
        crate = name.split(".")[0]
        passes = []
        path = os.path.join(base, name)
        with open(path, encoding="utf-8", errors="replace") as f:
            for line in f:
                m = PASS.search(line)
                if not m:
                    continue
                before, after, delta = int(m.group(2)), m.group(3), m.group(4)
                end = int(after) if after is not None else before
                start = before if after is not None else None
                add = int(delta) if delta is not None else None
                passes.append({"pass": m.group(5).strip(), "seconds": float(m.group(1)), "rss_end_mb": end,
                               "rss_start_mb": start, "added_mb": add})
        if not passes:
            continue
        complete = passes[-1]["pass"] == "total"
        rank = (complete, os.path.getmtime(path), len(passes))
        if crate not in best or rank > best[crate][0]:
            best[crate] = (rank, passes, name)
    for crate, (_, passes, name) in best.items():
        peak = max(passes, key=lambda p: p["rss_end_mb"])
        by_add = sorted((p for p in passes if p["added_mb"] is not None), key=lambda p: -p["added_mb"])[:TOP_PASSES]
        by_time = sorted(passes, key=lambda p: -p["seconds"])[:TOP_PASSES]
        timeline = [p for name in TIMELINE for p in passes if p["pass"] == name][:len(TIMELINE)]
        result[crate] = {"passes": len(passes), "peak_rss_mb": peak["rss_end_mb"], "peak_pass": peak["pass"], "file": name,
                         "timeline": timeline, "most_added": by_add, "most_time": by_time}
    return result


def main(argv):
    args = argv[1:]
    machine = None
    if "--machine" in args:
        i = args.index("--machine")
        with open(args[i + 1], encoding="utf-8") as f:
            machine = json.load(f)
        del args[i:i + 2]
    records_file, sizes_file, passes_folder, out = args[:4]
    records = read_records(records_file)
    sizes = read_sizes(sizes_file)
    rows = []
    for name, info in sizes.items():
        row = {"variant": name, "flags": info["flags"], "env": info["env"], "exit": info["exit"]}
        for crate in CRATES:
            call = call_of(records, name, crate)
            row[crate] = None if call is None else {
                "peak_mb": mb(call.get("maxrss_kb")), "wall_s": round(call["wall_ms"] / 1000, 1), "exit": call.get("exit"),
                "added": call.get("added") or [], "opt": call.get("opt"), "cgu": call.get("cgu"), "debuginfo": call.get("debuginfo"),
            }
        row["layout_rlib_mb"] = round(info["layout_rlib_bytes"] / 1e6, 1)
        row["so_mb"] = round(info["so_bytes"] / 1e6, 1)
        row["azul_rlib_mb"] = round(info["azul_rlib_bytes"] / 1e6, 1)
        peaks = [row[c]["peak_mb"] for c in CRATES if row[c] and row[c]["peak_mb"] is not None]
        row["peak_max_mb"] = max(peaks) if peaks else None
        row["under_4gib"] = None if not peaks else max(peaks) < GIB_MB
        row["phases"] = phases(passes_folder, name)
        rows.append(row)
    os.makedirs(out, exist_ok=True)
    document = {"v": 1, "machine": machine, "limit_mb": GIB_MB, "rows": rows}
    with open(os.path.join(out, "table.json"), "w", encoding="utf-8") as f:
        json.dump(document, f, indent=1)
    lines = []
    if machine:
        lines.append(f"Machine: {machine['cpu_model']}, {machine['cores_logical']} cores, {machine['ram_mb']} MB, {machine['kernel']}, {machine['rustc']}.\n")
    lines.append("| variant | flags | env | azul_layout peak MB | s | azul peak MB | s | rlib MB | libazul.so MB | under 4 GiB | exit |")
    lines.append("|---|---|---|---:|---:|---:|---:|---:|---:|---|---:|")
    for row in rows:
        def cell(crate, key):
            c = row[crate]
            return "-" if c is None or c[key] is None else str(c[key])
        under = "-" if row["under_4gib"] is None else ("yes" if row["under_4gib"] else "no")
        lines.append(f"| {row['variant']} | {row['flags'] or '-'} | {row['env'] or '-'} | {cell('azul_layout', 'peak_mb')} | {cell('azul_layout', 'wall_s')} | "
                     f"{cell('azul', 'peak_mb')} | {cell('azul', 'wall_s')} | {row['layout_rlib_mb']} | {row['so_mb']} | {under} | {row['exit']} |")
    for row in rows:
        for crate, info in row["phases"].items():
            lines.append("")
            lines.append(f"Phases of {crate} ({row['variant']}): {info['passes']} passes, the memory ends at {info['peak_rss_mb']} MB in `{info['peak_pass']}`.")
            lines.append("")
            lines.append("| pass | s | rss start MB | rss end MB | added MB |")
            lines.append("|---|---:|---:|---:|---:|")
            for p in info["timeline"]:
                lines.append(f"| {p['pass']} | {p['seconds']} | {p['rss_start_mb']} | {p['rss_end_mb']} | {p['added_mb']} |")
            lines.append("")
            lines.append("The passes that add the most:")
            lines.append("")
            lines.append("| pass | s | rss start MB | rss end MB | added MB |")
            lines.append("|---|---:|---:|---:|---:|")
            for p in info["most_added"]:
                lines.append(f"| {p['pass']} | {p['seconds']} | {p['rss_start_mb']} | {p['rss_end_mb']} | {p['added_mb']} |")
    with open(os.path.join(out, "table.md"), "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines))


main(sys.argv)
