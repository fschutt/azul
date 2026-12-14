#!/usr/bin/env python3
"""perf-layers.py: the three layers and the hottest symbols of a perf report, as a table for the job summary. Standard library only.

  perf report -i perf.data --stdio --no-children -g none --sort dso,sym -F overhead,dso,sym > report.txt
  python3 perf-layers.py report.txt --label NAME [--top 30] [--time time.txt] [--stat perf-stat.txt] [--native] [--out DIR]

Layers, by the shared object of each sample:
  generated code   the compiled WebAssembly of the guest: the perf map of `wasmer run --profiler perfmap` (/tmp/perf-<pid>.map) or anonymous
                   executable memory
  host             everything else in user space: the wasmer program, libc, the unwinder (a native run has only this layer)
  kernel           the kernel
With --native the host layer is called "user space" (a native run has no generated code).
--time is the output of `/usr/bin/time -v` (peak resident set and page faults are read from it; its elapsed time is NOT quoted: this is a
recorded run). --stat is the output of `perf stat` (task-clock, page faults and context switches are quoted; cycles and instructions only when
the runner's VM counts them, else the table says "not available").

Writes layers-<label>.md in --out and prints it (and appends it to $GITHUB_STEP_SUMMARY when that is set). The table is labelled "recorded rep"."""
import argparse
import os
import re
import sys

# the shared object may hold spaces: "[JIT] tid 10360" is what perf prints for the generated code of a perf map
LINE = re.compile(r"^\s*([0-9.]+)%\s+(.+?)\s+\[(.)\]\s+(.*?)\s*$")


def layer(dso, mark):
    d = dso.strip().lstrip("[")
    if mark == "k" or "kernel" in d or d.startswith("vmlinux"):
        return "kernel"
    if "anon" in d or ".map" in d or d.startswith(("JIT", "jit", "memfd", "/memfd", "perf-", "//anon")) or d.endswith("(deleted)"):
        return "generated code"
    return "host"


def read_report(path):
    rows = []
    for line in open(path, errors="replace"):
        m = LINE.match(line)
        if m:
            rows.append((float(m.group(1)), m.group(2), m.group(3), m.group(4)))
    return rows


def read_time(path):
    out = {}
    if not path or not os.path.exists(path):
        return out
    text = open(path, errors="replace").read()
    for key, rx in (
        ("peak resident set (kB)", r"Maximum resident set size \(kbytes\):\s*(\d+)"),
        ("major page faults", r"Major \(requiring I/O\) page faults:\s*(\d+)"),
        ("minor page faults", r"Minor \(reclaiming a frame\) page faults:\s*(\d+)"),
        ("voluntary context switches", r"Voluntary context switches:\s*(\d+)"),
    ):
        m = re.search(rx, text)
        if m:
            out[key] = int(m.group(1))
    return out


def read_stat(path):
    out = {}
    if not path or not os.path.exists(path):
        return out
    for line in open(path, errors="replace"):
        m = re.match(r"^\s*([0-9][0-9.,]*)\s+(?:msec\s+)?(task-clock|page-faults|context-switches|cpu-migrations|cycles|instructions)\b", line)
        if m:
            out[m.group(2)] = m.group(1)
        m = re.match(r"^\s*<not (supported|counted)>\s+(cycles|instructions)\b", line)
        if m:
            out[m.group(2)] = "not available"
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("report")
    ap.add_argument("--label", default="run")
    ap.add_argument("--top", type=int, default=30)
    ap.add_argument("--time")
    ap.add_argument("--stat")
    ap.add_argument("--native", action="store_true")
    ap.add_argument("--out", default=".")
    args = ap.parse_args()
    rows = read_report(args.report)
    listed = sum(r[0] for r in rows)
    shares = {"generated code": 0.0, "host": 0.0, "kernel": 0.0}
    for pct, dso, mark, sym in rows:
        shares[layer(dso, mark)] += pct
    host_name = "user space" if args.native else "host (wasmer, libc, unwinder)"
    out = ["### Where the time goes, recorded rep (%s)" % args.label, ""]
    out.append(
        "Recorded rep: perf is sampling, so the wall time of this repetition is not a result. %d symbols, shares are of all samples; perf listed %.1f%% of them." % (len(rows), listed)
    )
    out.append("")
    out.append("| layer | share |")
    out.append("|---|---:|")
    if not args.native:
        out.append("| generated code | %.1f%% |" % shares["generated code"])
    out.append("| %s | %.1f%% |" % (host_name, shares["host"]))
    out.append("| kernel | %.1f%% |" % shares["kernel"])
    if listed < 99.95:
        out.append("| not listed by perf | %.1f%% |" % (100.0 - listed))
    out.append("")
    out.append("#### The %d hottest symbols" % args.top)
    out.append("")
    out.append("| share | layer | object | symbol |")
    out.append("|---:|---|---|---|")
    for pct, dso, mark, sym in sorted(rows, key=lambda r: -r[0])[: args.top]:
        out.append("| %.2f%% | %s | %s | %s |" % (pct, layer(dso, mark).replace("host", "user space" if args.native else "host"), dso[:28], sym[:100].replace("|", "\\|")))
    t = read_time(args.time)
    s = read_stat(args.stat)
    out.append("")
    out.append("#### Counters, recorded rep")
    out.append("")
    out.append("| counter | value |")
    out.append("|---|---:|")
    for k in ("peak resident set (kB)", "major page faults", "minor page faults", "voluntary context switches"):
        out.append("| %s | %s |" % (k, t.get(k, "not available")))
    for k in ("task-clock", "page-faults", "context-switches", "cpu-migrations", "cycles", "instructions"):
        out.append("| perf stat %s | %s |" % (k, s.get(k, "not available")))
    out.append("")
    text = "\n".join(out)
    os.makedirs(args.out, exist_ok=True)
    with open(os.path.join(args.out, "layers-%s.md" % args.label), "w") as f:
        f.write(text)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a") as f:
            f.write(text + "\n")
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
