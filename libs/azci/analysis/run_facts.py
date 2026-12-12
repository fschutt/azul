#!/usr/bin/env python3
"""What one real run of a workflow looked like: wall time, jobs that ran, summed time, how many ran at once,
how long jobs waited for a runner. Input: the jobs of a run as one JSON object per line
(`gh api --paginate repos/<o>/<r>/actions/runs/<id>/jobs --jq '.jobs[]'`).

    python3 -I run_facts.py jobs-<id>.jsonl [...]
"""
import json
import sys
from datetime import datetime


def when(text):
    return datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").timestamp() if text else None


def klass(labels):
    text = " ".join(labels).lower()
    if "mac" in text:
        return "mac"
    if "windows" in text:
        return "windows"
    return "linux"


def peak(spans):
    events = []
    for start, end in spans:
        events.append((start, 1))
        events.append((end, -1))
    events.sort(key=lambda e: (e[0], e[1]))
    now = best = 0
    for _, step in events:
        now += step
        best = max(best, now)
    return best


def facts(path):
    jobs = [json.loads(line) for line in open(path) if line.strip()]
    ran = [j for j in jobs if j["conclusion"] not in ("skipped", None) and j["started_at"]]
    skipped = [j for j in jobs if j["conclusion"] == "skipped"]
    first = min(when(j["created_at"]) for j in jobs)
    last = max(when(j["completed_at"]) for j in jobs if j["completed_at"])
    spans = {}
    for j in ran:
        spans.setdefault(klass(j["labels"]), []).append((when(j["started_at"]), when(j["completed_at"])))
    waits = sorted(when(j["started_at"]) - when(j["created_at"]) for j in ran)
    return {
        "jobs": len(jobs), "ran": len(ran), "skipped": len(skipped),
        "failed": sum(1 for j in ran if j["conclusion"] == "failure"),
        "wall": last - first,
        "sum": sum(when(j["completed_at"]) - when(j["started_at"]) for j in ran),
        "peak": {k: peak(v) for k, v in spans.items()},
        "wait_median": waits[len(waits) // 2] if waits else 0,
        "wait_p90": waits[int(len(waits) * 0.9)] if waits else 0,
        "wait_max": waits[-1] if waits else 0,
    }


def main(paths):
    print(f"{'run':>12} {'jobs':>5} {'ran':>4} {'skip':>4} {'fail':>4} {'wall min':>8} {'sum min':>8}  peak at once        wait median/p90/max (s)")
    for path in paths:
        f = facts(path)
        name = path.rsplit("jobs-", 1)[-1].split(".")[0]
        peaks = " ".join(f"{k}={v}" for k, v in sorted(f["peak"].items()))
        print(f"{name:>12} {f['jobs']:>5} {f['ran']:>4} {f['skipped']:>4} {f['failed']:>4} {f['wall'] / 60:>8.1f} {f['sum'] / 60:>8.1f}  {peaks:<20} {f['wait_median']:.0f}/{f['wait_p90']:.0f}/{f['wait_max']:.0f}")


main(sys.argv[1:])
