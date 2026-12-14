#!/usr/bin/env python3
"""strace-top.py <summary file of strace -c> [N]: one line, the number of calls in total, the top N kinds by count and by time.

The time column of `strace -c` is the system time spent in the call, not the time the call waited. A thread that waits in futex shows few seconds.
"""
import sys


def parse(path):
    rows, total = [], None
    try:
        lines = open(path, errors="replace").read().splitlines()
    except OSError:
        return None, None
    for line in lines:
        t = line.split()
        if len(t) < 4:
            continue
        try:
            float(t[0])
            secs = float(t[1])
            if t[-1] == "total":
                # no usecs/call column in the last line: seconds, calls, [errors]
                total = (int(t[2]), secs)
                continue
            int(t[2])
            calls = int(t[3])
        except ValueError:
            continue
        rows.append((t[-1], calls, secs))
    return rows, total


def main():
    path = sys.argv[1]
    n = int(sys.argv[2]) if len(sys.argv) > 2 else 3
    rows, total = parse(path)
    if rows is None or total is None:
        print("no summary")
        return
    by_count = sorted(rows, key=lambda r: -r[1])[:n]
    by_time = sorted(rows, key=lambda r: -r[2])[:n]
    print("%d calls, %.3f s in the kernel | count: %s | time: %s" % (
        total[0], total[1],
        ", ".join("%s %d" % (r[0], r[1]) for r in by_count),
        ", ".join("%s %.3f s" % (r[0], r[2]) for r in by_time)))


main()
