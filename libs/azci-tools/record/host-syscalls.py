#!/usr/bin/env python3
"""host-syscalls.py: the system calls that the host process made in a recorded rep, as a table. Standard library only.

  perf trace -s -o summary.txt -- <command>        then   python3 host-syscalls.py summary.txt --kind perf-trace --label NAME
  strace -f -c -w -o summary.txt <command>         then   python3 host-syscalls.py summary.txt --kind strace --label NAME [--out DIR]

`perf trace -s` prints one table for every thread; the rows of a system call are added up here. `strace -f -c` prints one table for all
threads. With `strace -w` the time of a call is the time it took on the wall clock, so a call that waits (futex, poll, read of a pipe)
counts its whole wait. In both tools the sum over the threads is not the wall time, and a recorded rep is slower than a clean one: never
quote its wall time as a result.

Writes host-syscalls-<label>.md in --out (default the current folder), prints it, and appends it to $GITHUB_STEP_SUMMARY when that is set.
When no row can be read, the first lines of the file are printed instead, so that nothing is lost."""
import argparse
import os
import re
import sys

PERF_ROW = re.compile(r"^\s+([A-Za-z_][A-Za-z0-9_]*)\s+(\d+)\s+(\d+)\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)\s+([0-9.]+)\s+[0-9.]+%\s*$")


def read_perf_trace(path):
    rows = {}
    for line in open(path, errors="replace"):
        m = PERF_ROW.match(line)
        if not m:
            continue
        name, calls, errors, total, _lo, _avg, hi = m.group(1), int(m.group(2)), int(m.group(3)), float(m.group(4)), float(m.group(5)), float(m.group(6)), float(m.group(7))
        row = rows.setdefault(name, [0, 0, 0.0, 0.0])
        row[0] += calls
        row[1] += errors
        row[2] += total
        row[3] = max(row[3], hi)
    return {k: (v[0], v[1], v[2], v[3]) for k, v in rows.items()}


def read_strace(path):
    rows = {}
    for line in open(path, errors="replace"):
        parts = line.split()
        if len(parts) not in (5, 6) or not re.match(r"^[0-9.]+$", parts[0]) or not re.match(r"^[0-9.]+$", parts[1]) or not parts[3].isdigit():
            continue
        seconds, calls = float(parts[1]), int(parts[3])
        errors = int(parts[4]) if len(parts) == 6 else 0
        name = parts[-1]
        if name == "total" or not re.match(r"^[A-Za-z_][A-Za-z0-9_]*$", name):
            continue
        row = rows.setdefault(name, [0, 0, 0.0, 0.0])
        row[0] += calls
        row[1] += errors
        row[2] += seconds * 1000.0
        row[3] = max(row[3], float(parts[2]) / 1000.0)  # strace -c has no maximum: the mean is the best it says
    return {k: (v[0], v[1], v[2], v[3]) for k, v in rows.items()}


def table(rows, label, kind, top):
    total = sum(r[2] for r in rows.values()) or 1.0
    ranked = sorted(rows.items(), key=lambda kv: -kv[1][2])
    out = ["### Host system calls, recorded rep (%s, %s)" % (label, kind), ""]
    out.append(
        "Recorded rep: the tool slows the run down, so its wall time is not a result. The time of a call is %s; a call that waits counts its wait, and the sum over the threads is not the wall time."
        % ("its time from entry to exit (perf trace -s)" if kind == "perf-trace" else "its wall-clock time (strace -w)")
    )
    out.append("")
    out.append("| syscall | calls | errors | total ms | mean us | %s | share of the total |" % ("max ms" if kind == "perf-trace" else "mean ms (strace -c has no maximum)"))
    out.append("|---|---:|---:|---:|---:|---:|---:|")
    for name, (calls, errors, ms_total, ms_max) in ranked[:top]:
        out.append("| %s | %d | %d | %.2f | %.1f | %.3f | %.1f%% |" % (name, calls, errors, ms_total, 1000.0 * ms_total / max(calls, 1), ms_max, 100.0 * ms_total / total))
    if len(ranked) > top:
        rest = ranked[top:]
        out.append("| (%d more names) | %d | %d | %.2f | | | %.1f%% |" % (len(rest), sum(r[1][0] for r in rest), sum(r[1][1] for r in rest), sum(r[1][2] for r in rest), 100.0 * sum(r[1][2] for r in rest) / total))
    out.append("")
    out.append("%d calls in all, %d names." % (sum(r[0] for r in rows.values()), len(rows)))
    out.append("")
    return "\n".join(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("file")
    ap.add_argument("--kind", choices=("perf-trace", "strace"), required=True)
    ap.add_argument("--label", default="run")
    ap.add_argument("--top", type=int, default=20)
    ap.add_argument("--out", default=".")
    args = ap.parse_args()
    rows = read_perf_trace(args.file) if args.kind == "perf-trace" else read_strace(args.file)
    if not rows:
        text = "### Host system calls, recorded rep (%s, %s)\n\nNo row could be read. The first lines of the file:\n\n```\n%s\n```\n" % (
            args.label, args.kind, "".join(list(open(args.file, errors="replace"))[:40])
        )
    else:
        text = table(rows, args.label, args.kind, args.top)
    os.makedirs(args.out, exist_ok=True)
    with open(os.path.join(args.out, "host-syscalls-%s.md" % args.label), "w") as f:
        f.write(text)
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if summary:
        with open(summary, "a") as f:
            f.write(text + "\n")
    sys.stdout.write(text)
    return 0 if rows else 1


if __name__ == "__main__":
    sys.exit(main())
