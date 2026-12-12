#!/usr/bin/env python3
"""Writes the cost model of the planner: the seconds of every job, from real runs.

    python3 -I costs_from_runs.py out.toml rust-run-<id>.json [rust-run-<id>.json ...]
    python3 -I costs_from_runs.py --replay out.toml rust-run-<id>.json

Each input is `gh run view <id> --repo fschutt/azul --json jobs,createdAt`; the run id is the
number in the file name. For every job name the newest run in which the job succeeded decides
(a higher run id is newer). A job that never succeeded gets the seconds of its newest
non-skipped run and is listed under [partial]: a failed job stopped early, so its seconds are
too small. Skipped jobs are not in the model.

`[steps."<job>"]` gives the seconds of each step of the job by its name (the same name twice adds up). The planner
reads the steps that compile Rust from it (`--lanes`).

`[parts]` gives, for each job, the seconds of its steps that are not the job itself, by the name of
the step: setup (runner start, checkout, toolchains, packages), fetch (artifacts, caches) and return
(uploads, cache saves, the runner's cleanup). Everything else is the job. The names are matched by
the patterns below; a step the patterns do not know counts as the job.

With --replay the file holds the jobs that ran in that one run, with the seconds of that run
(`[meta] replay = true`): the planner then drops every job of the workflow that is not in the file,
the way the run skipped it.
"""
import json
import re
import sys
from datetime import datetime


def when(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00"))


SETUP = re.compile(
    r"^(Set up job|Initialize containers|Checkout|Run actions/checkout|Run dtolnay/rust-toolchain|Install Rust|"
    r"Run [^ ]*/setup-[^ ]*|Run [^ ]*/install-[^ ]*|Run actions/setup-|Set up |Install |Free disk space|"
    r"Run (ruby|fwilhe2|coursier|erlef|haskell|Bogdanp|goto-bus-stop|julia-actions|ocaml|mlugg|crystal-lang|dlang-community|"
    r"swift-actions|browser-actions|nttld|cargo-bins|taiki-e|Swatinem|mozilla-actions)/)")
FETCH = re.compile(r"^(Run actions/download-artifact|Download |Fetch |Restore |Run actions/cache(/restore)?@)")
RETURN = re.compile(r"^(Run actions/upload-artifact|Upload |Save |Post Run |Post |Complete job|Stop containers)")


def steps_of(job):
    """Seconds of each step by its name."""
    out = {}
    for step in job.get("steps", []):
        if not step.get("startedAt", "").startswith("20") or not step.get("completedAt", "").startswith("20"):
            continue
        seconds = round((when(step["completedAt"]) - when(step["startedAt"])).total_seconds())
        out[step["name"]] = out.get(step["name"], 0) + seconds
    return out


def parts_of(job):
    """[setup, fetch, return] seconds, by the names of the steps."""
    out = [0, 0, 0]
    for step in job.get("steps", []):
        if not step.get("startedAt", "").startswith("20") or not step.get("completedAt", "").startswith("20"):
            continue
        seconds = round((when(step["completedAt"]) - when(step["startedAt"])).total_seconds())
        name = step["name"]
        if RETURN.match(name):
            out[2] += seconds
        elif FETCH.match(name):
            out[1] += seconds
        elif SETUP.match(name):
            out[0] += seconds
    total = round((when(job["completedAt"]) - when(job["startedAt"])).total_seconds())
    while sum(out) > total and sum(out) > 0:
        out[out.index(max(out))] -= 1
    return out


def quote(text):
    return '"' + text.replace("\\", "\\\\").replace('"', '\\"') + '"'


def main(argv):
    replay = len(argv) > 1 and argv[1] == "--replay"
    if replay:
        argv = argv[:1] + argv[2:]
    if len(argv) < 3 or (replay and len(argv) != 3):
        sys.exit(__doc__)
    out, files = argv[1], argv[2:]
    runs = []
    for path in files:
        found = re.search(r"(\d{6,})", path.rsplit("/", 1)[-1])
        if not found:
            sys.exit(f"no run id in {path}")
        with open(path) as handle:
            runs.append((int(found.group(1)), json.load(handle)))
    runs.sort(key=lambda r: -r[0])
    good, partial = {}, {}
    for run_id, data in runs:
        for job in data["jobs"]:
            if job.get("conclusion") in (None, "skipped", "cancelled"):
                continue
            if not job.get("startedAt", "").startswith("20"):
                continue
            seconds = round((when(job["completedAt"]) - when(job["startedAt"])).total_seconds())
            if replay:
                good.setdefault(job["name"], (seconds, run_id, parts_of(job), steps_of(job)))
                continue
            table = good if job["conclusion"] == "success" else partial
            table.setdefault(job["name"], (seconds, run_id, parts_of(job), steps_of(job)))
    partial = {k: v for k, v in partial.items() if k not in good}
    if replay:
        lines = [
            f"# The jobs that ran in run {runs[0][0]}, with their seconds in that run. Made by",
            "# libs/azci/analysis/costs_from_runs.py --replay. The planner drops every other job.",
            "[meta]",
            f"runs = [{runs[0][0]}]",
            "replay = true",
            f"jobs = {len(good)}",
            "",
            "[seconds]",
        ]
    else:
        lines = [
            "# The cost model of the planner: seconds a job took in a real run of GitHub Actions.",
            "# Made by libs/azci/analysis/costs_from_runs.py. The planner reads it as a separate input,",
            "# so receipts of runs on our own nodes can replace it.",
            "[meta]",
            f"runs = [{', '.join(str(r) for r, _ in runs)}]",
            f"jobs = {len(good)}",
            f"partial = {len(partial)}",
            "",
            "[seconds]",
        ]
    for name in sorted(good):
        lines.append(f"{quote(name)} = {good[name][0]}")
    lines += ["", "# The run each job's seconds come from.", "[run]"]
    for name in sorted(good):
        lines.append(f"{quote(name)} = {good[name][1]}")
    lines += ["", "# [setup, fetch, return] seconds inside the seconds of the job, by the names of its steps.", "[parts]"]
    for name in sorted(good):
        lines.append(f"{quote(name)} = [{', '.join(str(n) for n in good[name][2])}]")
    for name in sorted(partial):
        lines.append(f"{quote(name)} = [{', '.join(str(n) for n in partial[name][2])}]")
    lines += ["", "# Jobs that never succeeded in these runs: seconds up to the failure.", "[partial]"]
    for name in sorted(partial):
        lines.append(f"{quote(name)} = {partial[name][0]}")
    lines += ["", "# Seconds of each step of a job, by the name of the step."]
    for name in sorted(good) + sorted(partial):
        steps = (good.get(name) or partial.get(name))[3]
        lines.append(f"[steps.{quote(name)}]")
        for step in sorted(steps):
            lines.append(f"{quote(step)} = {steps[step]}")
    with open(out, "w") as handle:
        handle.write("\n".join(lines) + "\n")
    sums = [sum(good[n][2][k] for n in good) for k in range(3)]
    total = sum(v[0] for v in good.values())
    print(f"{len(good)} jobs, {len(partial)} partial, from {len(runs)} runs; {total} s in all, "
          f"setup {sums[0]} s, fetch {sums[1]} s, return {sums[2]} s")


main(sys.argv)
