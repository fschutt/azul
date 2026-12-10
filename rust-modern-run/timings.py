#!/usr/bin/env python3
"""timings.py cargo-timing.html [TOPN]: wall time, summed unit time, parallelism and the longest units of a `cargo --timings` report."""
import json
import re
import sys

html = open(sys.argv[1], errors="replace").read()
topn = int(sys.argv[2]) if len(sys.argv) > 2 else 15
m = re.search(r"const UNIT_DATA = (\[.*?\]);\s*\n", html, re.S)
if not m:
    print("timings: no UNIT_DATA in", sys.argv[1])
    sys.exit(0)
units = json.loads(m.group(1))
wall = max(u["start"] + u["duration"] for u in units)
total = sum(u["duration"] for u in units)
print("units: %d, wall %.0f s, summed unit time %.0f s, average parallelism %.2f" % (len(units), wall, total, total / wall if wall else 0))
by = sorted(units, key=lambda u: -u["duration"])
print("-- longest units (name version mode: start, duration, rmeta ready)")
for u in by[:topn]:
    print("%7.1f s  start %7.1f  %s %s %s  rmeta %s" % (u["duration"], u["start"], u["name"], u["version"], u.get("mode", ""), u.get("rmeta_time")))
# idle: seconds where fewer than 2 units ran (the serial tail)
events = []
for u in units:
    events.append((u["start"], 1))
    events.append((u["start"] + u["duration"], -1))
events.sort()
busy = 0
last = 0.0
serial = 0.0
for t, d in events:
    if busy <= 1:
        serial += t - last
    busy += d
    last = t
print("seconds with at most one unit running: %.0f of %.0f (%.0f percent)" % (serial, wall, 100 * serial / wall if wall else 0))
# the last 10 units to finish: the tail that decides the wall time
tail = sorted(units, key=lambda u: -(u["start"] + u["duration"]))[:8]
print("-- last units to finish")
for u in tail:
    print("end %7.1f s  %s %s %s (%.1f s)" % (u["start"] + u["duration"], u["name"], u["version"], u.get("mode", ""), u["duration"]))
