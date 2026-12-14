#!/usr/bin/env python3
"""The GitHub side of `pipeline_4jobs.sh`: the seconds of four jobs of rust.yml, and of each of their steps, in runs that exist.

    python3 -I libs/azci/analysis/pipeline_github.py <out folder> [--runs 20] [--examine 60] [--workflow rust.yml] [--repo OWNER/NAME]

It asks the jobs API of the last finished runs of one workflow: one call for the list of runs, and one or two calls (100 jobs a page) for
each run that is read. The calls go through `gh api`, which holds the token; the token is never read, printed or written here. At most
--examine runs are read (default 60, so at most 121 calls). The calls are made one after the other, half a second apart, and a quota that is
spent (403) stops the script: it never waits and asks again.

For each of the four jobs and each run in which it finished with success:
    queue   started_at - created_at of the job            (the wait for a runner, as GitHub reports it)
    run     completed_at - started_at of the job           (all its steps, the setup included)
    total   queue + run
    step    completed_at - started_at of each step, by its number and name
The numbers are MEASURED: they are what GitHub reported for those runs. Each line names the run of its smallest and its largest value.
A step that was skipped (no start or end time, or a conclusion of skipped) counts as 0 s in the runs where it did not run, and the line says
in how many runs it ran.

Writes <out>/pipeline-github.json (the fields used, nothing else) and prints the table. Python 3.9 or later, the standard library only.
"""
import json
import statistics
import subprocess
import sys
import time
from datetime import datetime
from pathlib import Path

# the four jobs, by the name GitHub shows
JOBS = [
    "Generate bindings (Linux)",
    "azul-layout feature sets (printpdf)",
    "no_std check (azul-css, azul-core)",
    "Workspace E2E scenarios (build the test binary)",
]
# the id of each in rust.yml, for the lines of the other scripts
IDS = {
    "Generate bindings (Linux)": "codegen_linux",
    "azul-layout feature sets (printpdf)": "layout_feature_check",
    "no_std check (azul-css, azul-core)": "no_std_check",
    "Workspace E2E scenarios (build the test binary)": "test_lib_e2e_build",
}
MOST_PAGES = 4
MOST_RUNS = 60
MOST_EXAMINED = 100


class ServerError(Exception):
    """A 5xx answer: the run is left out and the script goes on. It is not asked again."""


def api(path):
    """One call of `gh api`; the answer as parsed JSON. A server error (5xx) raises ServerError; any other error ends the script with
    the text gh gave (no token is in it), a spent quota (403 or 429) among them."""
    done = subprocess.run(["gh", "api", path], capture_output=True, text=True, check=False)
    if done.returncode != 0:
        text = (done.stderr or done.stdout).strip().splitlines()
        first = text[0] if text else str(done.returncode)
        if "HTTP 5" in first:
            raise ServerError("gh api " + path.split("?")[0] + " failed: " + first)
        raise SystemExit("gh api " + path.split("?")[0] + " failed: " + first)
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
    """The job of rust.yml itself: the same name in the called workflow (`Demo apps / Generate bindings (Linux)`) is another job."""
    name = job.get("name", "")
    return name if name in JOBS else None


def row_of(run, job):
    steps = []
    for step in job.get("steps") or []:
        ran = step.get("conclusion") != "skipped" and step.get("started_at") and step.get("completed_at")
        steps.append(
            {
                "number": step.get("number"),
                "name": step.get("name"),
                "seconds": seconds(step.get("started_at"), step.get("completed_at")) if ran else None,
            }
        )
    return {
        "run": run["id"],
        "head_sha": run.get("head_sha", "")[:12],
        "queue": seconds(job.get("created_at"), job.get("started_at")),
        "run_s": seconds(job.get("started_at"), job.get("completed_at")),
        "total": seconds(job.get("created_at"), job.get("completed_at")),
        "labels": job.get("labels"),
        "steps": steps,
    }


def span(rows, key):
    """median, min and max of a column, with the run of the smallest and the largest."""
    values = [(r[key], r["run"]) for r in rows if r.get(key) is not None]
    if not values:
        return "no data"
    values.sort()
    median = statistics.median(v for v, _ in values)
    return f"median {median:.0f} s, min {values[0][0]} (run {values[0][1]}), max {values[-1][0]} (run {values[-1][1]})"


def step_table(rows):
    """One line for each step by number and name: how many runs ran it and its median seconds."""
    by = {}
    for row in rows:
        for step in row["steps"]:
            by.setdefault((step["number"], step["name"]), []).append((step["seconds"], row["run"]))
    lines = []
    for (number, name), values in sorted(by.items(), key=lambda item: (item[0][0] or 0)):
        ran = [(s, r) for s, r in values if s is not None]
        if not ran:
            lines.append(f"    {number:>3} {name}: did not run in {len(values)} of {len(values)} runs")
            continue
        ran.sort()
        median = statistics.median(s for s, _ in ran)
        lines.append(
            f"    {number:>3} {name}: median {median:.0f} s over {len(ran)} of {len(values)} runs, "
            f"max {ran[-1][0]} s (run {ran[-1][1]})"
        )
    return lines


def main(argv):
    args = list(argv)
    if not args:
        raise SystemExit("usage: pipeline_github.py <out folder> [--runs N] [--examine N] [--workflow FILE] [--repo OWNER/NAME]")
    out = Path(args.pop(0))
    wanted, workflow, repo, examine = 20, "rust.yml", "fschutt/azul", 60
    while args:
        flag = args.pop(0)
        if not args:
            raise SystemExit(flag + " needs a value")
        value = args.pop(0)
        if flag == "--runs":
            wanted = max(1, min(int(value), MOST_RUNS))
        elif flag == "--examine":
            examine = max(1, min(int(value), MOST_EXAMINED))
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
    left_out = []
    for run in runs[:examine]:
        if len(used) >= wanted:
            break
        found = 0
        try:
            jobs = jobs_of(repo, run["id"])
        except ServerError as why:
            left_out.append(f"{run['id']}: {why}")
            continue
        for job in jobs:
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
    document = {"repo": repo, "workflow": workflow, "runs": used, "listed": len(runs), "left_out": left_out, "rows": rows}
    (out / "pipeline-github.json").write_text(json.dumps(document, indent=1), encoding="utf-8")
    print(f"{repo} {workflow}: {len(used)} finished runs that ran at least one of the four jobs, {len(runs)} runs listed")
    print("runs: " + " ".join(str(r) for r in used))
    for line in left_out:
        print("left out (server error, not asked again): " + line)
    print()
    print("seconds, MEASURED: what the jobs API of GitHub reports for those runs (queue = started_at - created_at; run = completed_at - started_at)")
    for name in JOBS:
        found = rows[name]
        print(f"{IDS[name]} ({name}): {len(found)} runs")
        if not found:
            continue
        print(f"  queue wait  {span(found, 'queue')}")
        print(f"  run         {span(found, 'run_s')}")
        print(f"  total       {span(found, 'total')}")
        for line in step_table(found):
            print(line)


if __name__ == "__main__":
    main(sys.argv[1:])
