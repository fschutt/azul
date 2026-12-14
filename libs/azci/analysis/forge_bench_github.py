#!/usr/bin/env python3
"""The GitHub half of the forge benchmark, from runs that exist: queue wait, "Set up job", run time and total of a few jobs.

    python3 -I libs/azci/analysis/forge_bench_github.py <out folder> [--runs 20] [--examine 40] [--workflow rust.yml] [--repo fschutt/azul]

It asks the jobs API of the last finished runs of one workflow: one call for the list of runs and one or two calls (100 jobs a page) for
each run. The calls go through `gh api`, which holds the token; the token is never read, printed or written here. At most --examine runs are read (default 40, so at most 81 calls). The calls are one after
the other, half a second apart. A quota that is spent (403) stops the script: it never waits and asks again.

For each of the named jobs and each run in which it finished with success:
    queue   started_at - created_at of the job            (the wait for a runner, as GitHub reports it)
    setup   the step "Set up job"                          (the runner image and the actions it downloads)
    run     completed_at - started_at of the job           (all its steps, the setup included)
    total   completed_at - created_at of the job           (queue + run)
The numbers are MEASURED: they are what GitHub reported for those runs, and each line says which runs.

Writes <out>/jobs.json (the fields used, nothing else) and prints the table. Python 3.9 or later, the standard library only.
"""
import json
import statistics
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

# the jobs of the plan of item B, by the end of their name in the run (the name is "Demo apps / ..." for a called workflow)
JOBS = [
    "Plan (scripts/demo_apps.toml)",
    "Status table",
    "Apps (linux 1/4)",
    "Apps (linux 2/4)",
    "Apps (linux 3/4)",
    "Apps (linux 4/4)",
    "Generate bindings (Linux)",
    "libazul (lib-linux)",
]
MOST_PAGES = 4


def api(path):
    """One call of `gh api`; the answer as parsed JSON. An error ends the script with the text gh gave (no token is in it)."""
    done = subprocess.run(["gh", "api", path], capture_output=True, text=True, check=False)
    if done.returncode != 0:
        text = (done.stderr or done.stdout).strip().splitlines()
        raise SystemExit("gh api " + path.split("?")[0] + " failed: " + (text[0] if text else str(done.returncode)))
    time.sleep(0.5)
    return json.loads(done.stdout)


def seconds(start, end):
    if not start or not end:
        return None
    a = datetime.strptime(start, "%Y-%m-%dT%H:%M:%SZ")
    b = datetime.strptime(end, "%Y-%m-%dT%H:%M:%SZ")
    return int((b - a).total_seconds())


def jobs_of(repo, run_id):
    jobs = []
    for page in range(1, MOST_PAGES + 1):
        answer = api(f"repos/{repo}/actions/runs/{run_id}/jobs?per_page=100&page={page}&filter=latest")
        found = answer.get("jobs", [])
        jobs.extend(found)
        if len(found) < 100:
            break
    return jobs


def pick(job):
    """The name of the benchmark job this job is, or None."""
    name = job.get("name", "")
    for wanted in JOBS:
        if name.endswith(" / " + wanted) or name == wanted:
            return wanted
    return None


def row_of(run, job):
    steps = job.get("steps") or []
    setup = next((s for s in steps if s.get("name") == "Set up job"), None)
    return {
        "run": run["id"],
        "head_sha": run.get("head_sha", "")[:12],
        "created": job.get("created_at"),
        "queue": seconds(job.get("created_at"), job.get("started_at")),
        "setup": seconds(setup.get("started_at"), setup.get("completed_at")) if setup else None,
        "run_s": seconds(job.get("started_at"), job.get("completed_at")),
        "total": seconds(job.get("created_at"), job.get("completed_at")),
        "labels": job.get("labels"),
    }


def spread(values):
    values = sorted(v for v in values if v is not None)
    if not values:
        return "no data"
    q = statistics.quantiles(values, n=10, method="inclusive") if len(values) >= 10 else None
    p90 = f" p90 {q[8]:.0f}" if q else ""
    return f"median {statistics.median(values):.0f}{p90} min {values[0]} max {values[-1]}"


def main(argv):
    args = list(argv)
    if not args:
        raise SystemExit("usage: forge_bench_github.py <out folder> [--runs N] [--examine N] [--workflow FILE] [--repo OWNER/NAME]")
    out = Path(args.pop(0))
    wanted, workflow, repo, examine = 20, "rust.yml", "fschutt/azul", 40
    while args:
        flag = args.pop(0)
        value = args.pop(0)
        if flag == "--runs":
            wanted = max(1, min(int(value), 60))
        elif flag == "--examine":
            examine = max(1, min(int(value), 100))
        elif flag == "--workflow":
            workflow = value
        elif flag == "--repo":
            repo = value
        else:
            raise SystemExit("unknown option " + flag)
    out.mkdir(parents=True, exist_ok=True)
    listed = api(f"repos/{repo}/actions/workflows/{workflow}/runs?status=completed&per_page=100")
    runs = [r for r in listed.get("workflow_runs", []) if r.get("conclusion") in ("success", "failure")]
    rows = {name: [] for name in JOBS}
    used = []
    for run in runs[:examine]:
        if len(used) >= wanted:
            break
        found = 0
        for job in jobs_of(repo, run["id"]):
            name = pick(job)
            if name is None or job.get("conclusion") != "success":
                continue
            row = row_of(run, job)
            if row["queue"] is None or row["run_s"] is None:
                continue
            rows[name].append(row)
            found += 1
        if found:
            used.append(run["id"])
    (out / "jobs.json").write_text(json.dumps({"repo": repo, "workflow": workflow, "runs": used, "rows": rows}, indent=1), encoding="utf-8")
    print(f"{repo} {workflow}: {len(used)} finished runs that ran at least one of the jobs, {len(runs)} runs listed")
    print("runs: " + " ".join(str(r) for r in used))
    print()
    print("seconds, measured from the jobs API of those runs (queue = started_at - created_at; run = completed_at - started_at; total = queue + run)")
    for name in JOBS:
        found = rows[name]
        print(f"{name}: {len(found)} runs")
        if not found:
            continue
        for key, label in (("queue", "queue wait"), ("setup", "Set up job"), ("run_s", "run"), ("total", "total")):
            print(f"  {label:<11} {spread([r[key] for r in found])}")
        slow = max(found, key=lambda r: r["queue"])
        print(f"  longest queue {slow['queue']} s in run {slow['run']} (labels {slow['labels']})")


if __name__ == "__main__":
    main(sys.argv[1:])
