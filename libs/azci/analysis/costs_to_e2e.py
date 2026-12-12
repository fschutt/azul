#!/usr/bin/env python3
"""The jobs of a cost file (a replayed run) as a result file of the suite e2e, for `AzCI bench cost`.

    python3 -I costs_to_e2e.py <costs.toml> <wall seconds> <out.json> [name]

The platform of a job is read from its name (macos, windows; anything else is linux).
"""
import json
import re
import sys


def main(argv):
    source, wall, out = argv[1], float(argv[2]), argv[3]
    name = argv[4] if len(argv) > 4 else "replay"
    jobs = []
    section = ""
    for line in open(source, encoding="utf-8"):
        line = line.strip()
        if line.startswith("["):
            section = line
            continue
        found = re.match(r'^"(.*)"\s*=\s*(\d+)\s*$', line)
        if section == "[seconds]" and found:
            job, seconds = found.group(1), int(found.group(2))
            low = job.lower()
            platform = "macos" if "macos" in low or "ios" in low else "windows" if "windows" in low else "linux"
            jobs.append({"name": job, "platform": platform, "seconds": seconds})
    with open(out, "w", encoding="utf-8") as handle:
        json.dump({"format": 1, "suite": "e2e", "name": name, "wall_seconds": wall, "jobs": jobs}, handle, indent=1)
    print(f"{len(jobs)} jobs written to {out}")


main(sys.argv)
