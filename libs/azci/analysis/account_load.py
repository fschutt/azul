#!/usr/bin/env python3
"""How many jobs of one GitHub account ran at once, from the jobs of all runs in a window.

    python3 -I account_load.py <folder with one <run id>.jsonl per run> <from> <to>

`from` and `to` are UTC times like 2026-12-05T08:21:00Z. Prints the peak of all jobs, of the macOS jobs,
and how long the total sat at its peak: the number that tells the concurrency limit of the plan.
"""
import glob
import json
import os
import sys
from datetime import datetime, timezone


def when(text):
    return datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp() if text else None


def load(folder):
    jobs = []
    for path in glob.glob(os.path.join(folder, "*.jsonl")):
        for line in open(path):
            if not line.strip():
                continue
            j = json.loads(line)
            if j.get("conclusion") == "skipped" or not j.get("started_at") or not j.get("completed_at"):
                continue
            labels = " ".join(j.get("labels") or []).lower()
            jobs.append((when(j["started_at"]), when(j["completed_at"]), "mac" if "mac" in labels else "other", j["run_id"]))
    return jobs


def series(jobs, a, b):
    events = []
    for start, end, kind, _ in jobs:
        if end <= a or start >= b:
            continue
        events.append((max(start, a), 1, kind))
        events.append((min(end, b), -1, kind))
    events.sort(key=lambda e: (e[0], e[1]))
    return events


def main(argv):
    folder, a, b = argv[1], when(argv[2]), when(argv[3])
    jobs = load(folder)
    events = series(jobs, a, b)
    total = mac = 0
    peak = peak_mac = 0
    at_peak = 0.0
    last = a
    history = {}
    for time, step, kind in events:
        history[total] = history.get(total, 0.0) + (time - last)
        last = time
        total += step
        mac += step if kind == "mac" else 0
        peak = max(peak, total)
        peak_mac = max(peak_mac, mac)
    top = sorted(history.items())[-4:]
    print(f"jobs in the window: {sum(1 for j in jobs if j[1] > a and j[0] < b)}; peak at once {peak} (macOS {peak_mac})")
    print("seconds spent at the highest levels: " + ", ".join(f"{k} jobs {v:.0f} s" for k, v in top))


main(sys.argv)
