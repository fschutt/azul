#!/usr/bin/env python3
"""One table of the flag sweeps: flag -> peak memory -> wall time -> size, for azul_layout and azul.

    python3 -I sweep_merge.py <out folder> <name>=<table.json> [<name>=<table.json> ...]

Each table.json is the result of one `sweep.sh` run (sweep_table.py). A name is the group and the run id (`layout1-48935860367`).
Writes sweep.json and sweep.md into the out folder. A peak is in MB, a time in seconds, a size in MB (10^6 bytes).
A variant of a group that rebuilds one package is measured in a warm target folder; `cold` and the variants of the group
`cold` build everything from nothing, which is what a run does. Their peaks differ (see the table).
"""
import json
import os
import sys


def main(argv):
    out, inputs = argv[1], argv[2:]
    groups = []
    for item in inputs:
        name, path = item.split("=", 1)
        with open(path, encoding="utf-8") as handle:
            groups.append((name, json.load(handle)))
    lines = ["# Flags for azul_layout and azul: peak memory, wall time and size", "",
             "Peak is the largest resident set of one rustc call (`/usr/bin/time`), the limit is 4096 MB. `rebuild` is the build of one package",
             "in a warm target folder, `cold` the whole library from nothing. The flags are added at run time (AZCI_RUSTC_FLAGS), nothing in a",
             "Cargo.toml changes. Size: the shared library `libazul.so` (the base is 81.5 MB) and the rlib of azul_layout.", ""]
    result = []
    for name, table in groups:
        machine = table.get("machine", {})
        lines += ["## %s" % name, "", "Machine: %s, %d cores, %d MB, %s." % (machine.get("cpu_model", "?"), machine.get("cores_logical", 0), machine.get("ram_mb", 0), machine.get("rustc", "")), "",
                  "| variant | flags | env | azul_layout MB | s | azul MB | s | libazul.so MB | azul_layout rlib MB | under 4 GiB |", "|---|---|---|---:|---:|---:|---:|---:|---:|---|"]
        for row in table["rows"]:
            layout, azul = row.get("azul_layout") or {}, row.get("azul") or {}
            cell = lambda d, k, f: (f % d[k]) if d.get(k) is not None else "-"
            lines.append("| %s | %s | %s | %s | %s | %s | %s | %.1f | %s | %s |" % (
                row["variant"], row.get("flags") or "-", row.get("env") or "-",
                cell(layout, "peak_mb", "%d"), cell(layout, "wall_s", "%.1f"), cell(azul, "peak_mb", "%d"), cell(azul, "wall_s", "%.1f"),
                row.get("so_mb", 0), ("%.1f" % row["layout_rlib_mb"]) if row.get("layout_rlib_mb") else "-", "yes" if row.get("under_4gib") else "no"))
            result.append({"group": name, "machine": machine.get("cpu_model"), **row})
        lines.append("")
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "sweep.json"), "w", encoding="utf-8") as handle:
        json.dump(result, handle, indent=1)
    with open(os.path.join(out, "sweep.md"), "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")
    print("\n".join(lines))


main(sys.argv)
