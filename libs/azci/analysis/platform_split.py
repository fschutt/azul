#!/usr/bin/env python3
"""The job-minutes of one run, by platform.

    python3 -I platform_split.py <jobs of one run, one JSON object per line> [--json]

The lines are what `gh api --paginate repos/<o>/<r>/actions/runs/<id>/jobs --jq '.jobs[] | {...}'` gives:
`name`, `conclusion`, `labels`, `started_at`, `completed_at`. A job that did not run (skipped, or no
runner label) is left out. Minutes are from the start of the job to its end. Billed minutes round each job up
to a whole minute, as GitHub does. The list prices are the standard-runner rates, per minute, in USD:
Linux 2-core 0.006, Windows 2-core 0.010, macOS 0.062 (see prices.json for the source and the date); a
public repository pays none of it.
"""
import json
import math
import sys
from datetime import datetime

LIST_PRICE = {"Linux": 0.006, "Windows": 0.010, "macOS": 0.062}


def when(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()


def platform(label):
    text = label.lower()
    return "macOS" if "mac" in text else "Windows" if "win" in text else "Linux"


def main(argv):
    rows = []
    for line in open(argv[1]):
        if line.strip():
            rows.append(json.loads(line))
    parts = {}
    for job in rows:
        if job.get("conclusion") == "skipped" or not job.get("started_at") or not job.get("completed_at") or not job.get("labels"):
            continue
        seconds = when(job["completed_at"]) - when(job["started_at"])
        part = parts.setdefault(platform(job["labels"][0]), {"jobs": 0, "seconds": 0.0, "billed_minutes": 0, "longest": []})
        part["jobs"] += 1
        part["seconds"] += seconds
        part["billed_minutes"] += max(1, math.ceil(seconds / 60))
        part["longest"].append((round(seconds), job["name"]))
    total_seconds = sum(p["seconds"] for p in parts.values())
    order = [name for name in ("Linux", "Windows", "macOS") if name in parts]
    result = {"jobs": sum(p["jobs"] for p in parts.values()), "job_minutes": round(total_seconds / 60, 1), "platforms": {}}
    for name in order:
        part = parts[name]
        result["platforms"][name] = {
            "jobs": part["jobs"],
            "job_minutes": round(part["seconds"] / 60, 1),
            "share_percent": round(part["seconds"] / total_seconds * 100, 1),
            "billed_minutes": part["billed_minutes"],
            "list_price_usd": round(part["billed_minutes"] * LIST_PRICE[name], 2),
            "longest": [{"seconds": s, "job": n} for s, n in sorted(part["longest"], reverse=True)[:3]],
        }
    result["list_price_usd"] = round(sum(p["list_price_usd"] for p in result["platforms"].values()), 2)
    if "--json" in argv:
        print(json.dumps(result, indent=1))
        return
    print(f"{result['jobs']} jobs ran, {result['job_minutes']} job-minutes (start to end of each job)\n")
    print("| platform | jobs | job-minutes | share | billed minutes (each job rounded up) | list price (USD) | longest jobs |")
    print("|---|---:|---:|---:|---:|---:|---|")
    for name in order:
        p = result["platforms"][name]
        longest = "; ".join(f"{x['job']} {x['seconds']} s" for x in p["longest"])
        print(f"| {name} | {p['jobs']} | {p['job_minutes']} | {p['share_percent']} % | {p['billed_minutes']} | {p['list_price_usd']} | {longest} |")
    print(f"\nlist price of the run: {result['list_price_usd']} USD (standard runners; a public repository pays nothing)")


main(sys.argv)
