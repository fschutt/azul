#!/usr/bin/env python3
"""Do the caches of rust.yml hit in the real runs? Counts the steps that restore a cache (actions/cache) in the job lists of
runs, and what each took. A restore that finds nothing takes 0 to 2 seconds ("Cache not found"); a restore of a build cache
of 1 GB takes tens of seconds.

    python3 -I hosted_cache.py <folder with rust-run-<id>.json> [<folder with job logs>]

The job list is `gh run view <id> --json jobs`. The job logs (optional) are searched for the cache lines of actions/cache.
"""
import datetime
import glob
import json
import os
import re
import sys

STEP = re.compile(
    r"^(Check .*cache|Rust build cache|Cache codegen output|Cache the azul-doc binary|Check E2E DLL artifact cache|"
    r"Check docs PDF cache|Check mobile build artifact cache|Check cross-build artifact cache|Check ICU parity cache)$"
)
RESTORE_SECONDS = 4


def seconds(text):
    if not text or text.startswith("0001"):
        return 0
    return datetime.datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").timestamp()


def main(argv):
    folder = argv[1]
    total = restored = 0
    for path in sorted(glob.glob(os.path.join(folder, "rust-run-*.json"))):
        run = json.load(open(path))
        steps = hits = 0
        notes = []
        for job in run["jobs"]:
            for step in job["steps"]:
                if STEP.match(step["name"]) and step["conclusion"] == "success":
                    steps += 1
                    took = seconds(step["completedAt"]) - seconds(step["startedAt"])
                    if took >= RESTORE_SECONDS:
                        hits += 1
                        notes.append(f"{job['name']}: {step['name']} {took:.0f} s")
        total += steps
        restored += hits
        print(f"run {os.path.basename(path)[9:-5]} {run.get('createdAt', '')[:10]}: {steps} cache steps, {hits} took {RESTORE_SECONDS} s or more" + "".join(f"\n    {n}" for n in notes))
    print(f"all: {total} cache steps, {restored} restored something")
    if len(argv) > 2:
        found = primary = 0
        missing = 0
        for path in sorted(glob.glob(os.path.join(argv[2], "*.log"))):
            text = open(path, errors="replace").read()
            missing += len(re.findall(r"Cache not found for input keys", text))
            found += len(re.findall(r"Cache restored from key", text))
            primary += len(re.findall(r"Cache hit occurred on the primary key", text))
        print(f"job logs: {missing} not found, {found} restored, {primary} of them on the primary key")


main(sys.argv)
