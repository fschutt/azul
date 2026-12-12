#!/usr/bin/env python3
"""The inputs to replay real runs of a workflow through the planner.

    python3 -I replay_inputs.py <out folder> <runs folder> <all jobs folder> <run id>:<sha> ...

`runs folder` holds `rust-run-<id>.json` (`gh run view <id> --json jobs,createdAt,updatedAt`), `all jobs
folder` holds one `<run id>.jsonl` per run of the repository around the time (`gh api --paginate
repos/<o>/<r>/actions/runs/<id>/jobs --jq '.jobs[] | {...}'`): the runs that took the slots of the account.
`runs folder/runs.jsonl` has `{id, created_at, updated_at}` of the runs (`gh api --paginate .../actions/runs`).

For every run it writes, into `<out folder>/<id>/`:
    costs.toml    the jobs that ran in this run, with their seconds in it (costs_from_runs.py --replay)
    ideal.toml    runners without a limit and without a start delay: only `needs` and the seconds count
    limits.toml   the limits of the plan (18 jobs at once, 5 on macOS) and the start of a runner
    account.toml  the same, with the jobs of all other runs as spans in which they hold slots
    run.json      what was measured: wall time (created to updated), jobs, the sha
"""
import glob
import json
import os
import subprocess
import sys
from datetime import datetime, timezone

HERE = os.path.dirname(os.path.abspath(__file__))
START_DELAY_S = 3
# A free plan allows 20 jobs at once. 18 fits the seven replayed runs best (calibrate.sh): other repositories of the account take the rest.
TOTAL = 18
MAC = 5


def when(text):
    return datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=timezone.utc).timestamp() if text else None


def klass(labels):
    text = " ".join(labels or []).lower()
    return "mac" if "mac" in text else "other"


def nodes(linux, windows, mac, limited, queue=None):
    pool = lambda *names: ("pool = [" + ", ".join(f'"{n}"' for n in names) + "]\n") if limited else ""
    delay = f"start_delay_s = {START_DELAY_S}\n" if limited else ""
    queue = queue or {}
    out = ""
    # a hosted runner has the system and the architecture of its label: Apple silicon for macos-15, Intel for macos-15-intel;
    # both Mac pools count against the same limit of the account (the pool gh-mac)
    for name, count, os_name, arch, cores, memory, names in (
        ("gh-linux", linux, "linux", "x64", 4, 16, ("gh",)),
        ("gh-windows", windows, "windows", "x64", 4, 16, ("gh",)),
        ("gh-mac", mac, "macos", "arm64", 3, 7, ("gh", "gh-mac")),
        ("gh-mac-intel", mac, "macos", "x64", 4, 14, ("gh", "gh-mac")),
    ):
        out += f'[[node]]\nname = "{name}"\ncount = {count}\nos = "{os_name}"\narch = "{arch}"\n'
        wait = f"queue_delay_s = {queue[os_name]}\n" if queue.get(os_name) else ""
        out += f'cores = {cores}\nmemory_gb = {memory}\ntier = "cloud"\nnative = true\nsame_os = true\n{pool(*names)}{delay}{wait}\n'
    return out


def pools():
    return f"[pool.gh]\nslots = {TOTAL}\n\n[pool.gh-mac]\nslots = {MAC}\n"


def main(argv):
    if len(argv) < 5:
        sys.exit(__doc__)
    out, runs_dir, jobs_dir, pairs = argv[1], argv[2], argv[3], argv[4:]
    background = {}
    waits = {}
    for path in glob.glob(os.path.join(jobs_dir, "*.jsonl")):
        for line in open(path):
            if not line.strip():
                continue
            job = json.loads(line)
            if job.get("conclusion") == "skipped" or not job.get("started_at") or not job.get("completed_at"):
                continue
            background.setdefault(str(job["run_id"]), []).append(
                (when(job["started_at"]), when(job["completed_at"]), klass(job.get("labels"))))
            text = " ".join(job.get("labels") or []).lower()
            system = "macos" if "mac" in text else "windows" if "windows" in text else "linux"
            if job.get("created_at") and str(job["run_id"]) in [p.split(":")[0] for p in pairs]:
                waits.setdefault(str(job["run_id"]), {}).setdefault(system, []).append(
                    max(0, round(when(job["started_at"]) - when(job["created_at"]))))
    times = {}
    for line in open(os.path.join(runs_dir, "runs.jsonl")):
        if line.strip():
            item = json.loads(line)
            times[str(item["id"])] = (item["created_at"], item["updated_at"])
    for pair in pairs:
        run_id, sha = pair.split(":")
        data = json.load(open(os.path.join(runs_dir, f"rust-run-{run_id}.json")))
        created, updated = times[run_id]
        start, end = when(created), when(updated)
        folder = os.path.join(out, run_id)
        os.makedirs(folder, exist_ok=True)
        subprocess.run([sys.executable, "-I", os.path.join(HERE, "costs_from_runs.py"), "--replay",
                        os.path.join(folder, "costs.toml"), os.path.join(runs_dir, f"rust-run-{run_id}.json")],
                       check=True, capture_output=True)
        total, mac = [], []
        for other, jobs in background.items():
            if other == run_id:
                continue
            for a, b, kind in jobs:
                if b <= start or a >= end:
                    continue
                span = [max(0, round(a - start)), max(0, round(b - start))]
                total.append(span)
                if kind == "mac":
                    mac.append(span)
        total.sort()
        mac.sort()
        header = f"# Replay of run {run_id}. Made by libs/azci/analysis/replay_inputs.py.\n"
        with open(os.path.join(folder, "ideal.toml"), "w") as handle:
            handle.write(header + "# No limit, no start delay: only the needs and the seconds of the jobs count.\n"
                         + nodes(60, 30, 30, False))
        with open(os.path.join(folder, "limits.toml"), "w") as handle:
            handle.write(header + "# The limits of the plan alone: 18 jobs at once, 5 on macOS, a runner needs "
                         f"{START_DELAY_S} s to start.\n" + nodes(20, 20, 5, True) + pools())
        with open(os.path.join(folder, "account.toml"), "w") as handle:
            handle.write(header + "# The limits, and the jobs of other runs of the account as spans in which they hold slots.\n"
                         + nodes(20, 20, 5, True) + pools()
                         + "\n[busy]\ngh = " + json.dumps(total) + "\ngh-mac = " + json.dumps(mac) + "\n")
        # the wait the account's own limits do not explain: the median wait of each system in the OTHER runs
        # of this table, a fit and not a measurement of this run
        queue = {}
        for system in ("linux", "windows", "macos"):
            values = sorted(w for other, by in waits.items() if other != run_id for w in by.get(system, []))
            queue[system] = values[len(values) // 2] if values else 0
        with open(os.path.join(folder, "queued.toml"), "w") as handle:
            handle.write(header + "# The account variant, and a wait before a runner is there that holds no slot: the median wait "
                         f"of each system in the other runs of the table ({queue}).\n"
                         + nodes(20, 20, 5, True, queue) + pools()
                         + "\n[busy]\ngh = " + json.dumps(total) + "\ngh-mac = " + json.dumps(mac) + "\n")
        # the same, with the median wait of this run's own jobs: a fit, to see whether the model is right
        # when the wait is known
        own = {}
        for system in ("linux", "windows", "macos"):
            values = sorted(waits.get(run_id, {}).get(system, []))
            own[system] = values[len(values) // 2] if values else 0
        with open(os.path.join(folder, "waited.toml"), "w") as handle:
            handle.write(header + "# The account variant, and the median wait of this run's own jobs for each system "
                         f"({own}): a fit to this run, not a prediction.\n"
                         + nodes(20, 20, 5, True, own) + pools()
                         + "\n[busy]\ngh = " + json.dumps(total) + "\ngh-mac = " + json.dumps(mac) + "\n")
        jobs = data["jobs"]
        ran = [j for j in jobs if j.get("conclusion") not in (None, "skipped", "cancelled") and j.get("startedAt", "").startswith("20")]
        json.dump({"run": int(run_id), "sha": sha, "measured_s": round(end - start), "jobs": len(jobs), "ran": len(ran),
                   "background_spans": len(total)}, open(os.path.join(folder, "run.json"), "w"))
        print(f"{run_id}: measured {round(end - start)} s, {len(ran)} of {len(jobs)} jobs ran, {len(total)} spans of other runs")


main(sys.argv)
