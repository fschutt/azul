#!/usr/bin/env python3
"""How much of the compile work of a workflow is done more than once, from cargo's unit graphs.

    python3 -I overlap.py unit-graphs.json.gz rust-run-<id>.json out-folder [--test-share 0.5]

`unit-graphs.json.gz` is made by unit_graphs.py: for each distinct cargo command, the units cargo would
compile, each with four keys (full, without profile, without mode, without both) and a weight. The run JSON
(`gh run view <id> --json jobs`) says when each step of each job ran and for how long: the real step
seconds are spread over the units of the step by their weights, so a unit's seconds are an estimate.

For every pair of jobs that compile the same unit, the later one repeats the work. The classes, in this order:
  identical     the same unit: same package and version, features, profile, target, mode, flags, system
  profile-only  the same unit but for the profile (dev against release, or opt-level, debug info)
  check-build   a `check` unit whose `build` of the same unit (same profile) was compiled by an earlier job
  check-build-profile   the same, with another profile
Only units of different jobs count: cargo reuses what it has compiled within one job.

Two ways to say when the first compile is there for the second: `any` (the producer is any earlier job:
the upper bound, as if the second waited) and `strict` (the producer's step ended before the consumer's step
started in the real run). Writes `savings-strict.toml` and `savings-any.toml` for `AzCI plan --savings`
(`[saved]`: seconds per job that a shared cache would save) and `overlap.md`.
"""
import gzip
import json
import os
import re
import sys
from datetime import datetime

COMPILE_SHARE = {"build": 1.0, "check": 1.0, "clippy": 1.0, "doc": 1.0, "rustc": 1.0, "test": 0.5, "bench": 0.5, "run": 0.5}


def when(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00")).timestamp()


def template_regex(name):
    pieces = re.split(r"\$\{\{.*?\}\}", name)
    return re.compile("^" + ".+?".join(re.escape(p) for p in pieces) + "$")


def step_times(run):
    """(job name, step name) -> (start, end, seconds, conclusion), and job name -> (start, end)."""
    steps, jobs = {}, {}
    for job in run["jobs"]:
        if job.get("conclusion") in (None, "skipped") or not job.get("startedAt", "").startswith("20"):
            continue
        jobs[job["name"]] = (when(job["startedAt"]), when(job["completedAt"]))
        for step in job.get("steps", []):
            if step.get("conclusion") in (None, "skipped") or not step.get("startedAt", "").startswith("20"):
                continue
            a, b = when(step["startedAt"]), when(step["completedAt"])
            steps[(job["name"], step["name"])] = (a, b, max(1, round(b - a)), step["conclusion"])
    return steps, jobs


def executions(data, steps, jobs):
    """One record per (real job, step) that runs graph-able cargo commands."""
    names = list(jobs)
    rows = {}
    unmatched = 0
    for number, use in enumerate(data["uses"]):
        for job, step in use["places"]:
            real = [job] if job in jobs else [n for n in names if template_regex(job).match(n)] if "${{" in job else []
            found = False
            for name in real:
                times = steps.get((name, step))
                if not times:
                    continue
                found = True
                rows.setdefault((name, step), {"job": name, "step": step, "start": times[0], "end": times[1],
                                               "seconds": times[2], "uses": []})["uses"].append(number)
            if not found:
                unmatched += 1
    return list(rows.values()), unmatched


def main(argv):
    args = [a for a in argv[1:] if not a.startswith("--")]
    test_share = 0.5
    if "--test-share" in argv:
        test_share = float(argv[argv.index("--test-share") + 1])
        args = [a for a in args if a != argv[argv.index("--test-share") + 1]]
    if len(args) < 3:
        sys.exit(__doc__)
    data = json.load(gzip.open(args[0], "rt"))
    run = json.load(open(args[1]))
    out = args[2]
    os.makedirs(out, exist_ok=True)
    share = dict(COMPILE_SHARE, test=test_share, bench=test_share, run=test_share)
    steps, jobs = step_times(run)
    execs, unmatched = executions(data, steps, jobs)
    uses = data["uses"]

    # unit seconds per execution: the step seconds, the compile share of the command, by weight
    for e in execs:
        total_w = sum(r[4] for n in e["uses"] for r in uses[n]["rows"] if uses[n]["status"] == "ok") or 1
        compile_s = 0.0
        for n in e["uses"]:
            if uses[n]["status"] == "ok":
                compile_s += e["seconds"] * share.get(uses[n]["sub"], 1.0) * sum(r[4] for r in uses[n]["rows"]) / total_w
        e["units"] = []
        for n in e["uses"]:
            if uses[n]["status"] != "ok":
                continue
            for r in uses[n]["rows"]:
                e["units"].append((r, compile_s * r[4] / total_w))
        e["compile_s"] = compile_s
    execs = [e for e in execs if e["units"]]
    execs.sort(key=lambda e: (e["start"], e["job"], e["step"]))

    total = sum(s for e in execs for _, s in e["units"])
    classes = ["identical", "profile-only", "check-build", "check-build-profile"]
    result = {m: {c: 0.0 for c in classes} for m in ("any", "strict")}
    third = {m: 0.0 for m in ("any", "strict")}
    saved = {m: {c: {} for c in classes} for m in ("any", "strict")}
    by_job_total = {}
    for e in execs:
        by_job_total[e["job"]] = by_job_total.get(e["job"], 0.0) + sum(s for _, s in e["units"])

    # for each key level: the executions (index, end time, mode) that compiled it, earlier ones first
    seen_full, seen_noprofile, seen_build_nomode, seen_build_noboth = {}, {}, {}, {}
    for index, e in enumerate(execs):
        mine = {}
        for r, seconds in e["units"]:
            full, noprofile, nomode, noboth, _, mode, name, is_path, kind, profile = r
            if full in mine:
                continue
            mine[full] = True
            for method in ("any", "strict"):
                def earlier(table, key, method=method):
                    # a producer in another job; for `strict`, one that ended before this step started
                    for other, end in table.get(key, []):
                        if execs[other]["job"] == e["job"]:
                            continue
                        if method == "any" or end <= e["start"]:
                            return True
                    return False
                if earlier(seen_full, full):
                    klass = "identical"
                elif earlier(seen_noprofile, noprofile):
                    klass = "profile-only"
                elif mode == "check" and earlier(seen_build_nomode, nomode):
                    klass = "check-build"
                elif mode == "check" and earlier(seen_build_noboth, noboth):
                    klass = "check-build-profile"
                else:
                    continue
                result[method][klass] += seconds
                if not is_path:
                    third[method] += seconds
                saved[method][klass][e["job"]] = saved[method][klass].get(e["job"], 0.0) + seconds
        for r, _ in e["units"]:
            full, noprofile, nomode, noboth, _, mode = r[0], r[1], r[2], r[3], r[4], r[5]
            seen_full.setdefault(full, []).append((index, e["end"]))
            seen_noprofile.setdefault(noprofile, []).append((index, e["end"]))
            if mode == "build":
                seen_build_nomode.setdefault(nomode, []).append((index, e["end"]))
                seen_build_noboth.setdefault(noboth, []).append((index, e["end"]))

    lines = []
    summary = data["summary"]
    lines.append(f"Unit graphs: {summary['ok']} cargo commands gave a graph, {summary['skipped']} are not a build of the workspace, "
                 f"{summary['failed']} failed. {len(execs)} (job, step) executions of the run have a graph; "
                 f"{unmatched} places of commands did not run in this run.")
    lines.append(f"Compile share of a step: build/check/clippy/doc 1.0, test/run/bench {test_share} (assumed). "
                 f"Total unit seconds spread over the executions: {total:.0f} s ({total / 3600:.1f} h).")
    lines.append("")
    lines.append("| class | strict (producer finished first): seconds | share | any earlier job: seconds | share |")
    lines.append("|---|---:|---:|---:|---:|")
    for c in classes:
        s, a = result["strict"][c], result["any"][c]
        lines.append(f"| {c} | {s:.0f} | {s / total * 100:.1f} % | {a:.0f} | {a / total * 100:.1f} % |")
    s_all, a_all = sum(result["strict"].values()), sum(result["any"].values())
    lines.append(f"| all | {s_all:.0f} | {s_all / total * 100:.1f} % | {a_all:.0f} | {a_all / total * 100:.1f} % |")
    lines.append("")
    lines.append(f"Of the duplicate seconds, units of crates.io and git (not of the workspace): strict {third['strict']:.0f} s, any {third['any']:.0f} s.")
    # the commands with no graph
    skipped = {}
    for number, use in enumerate(uses):
        if use["status"] == "ok":
            continue
        skipped.setdefault((use["sub"], use["why"]), []).append(number)
    lines.append("")
    lines.append("| cargo command without a graph | commands | reason |")
    lines.append("|---|---:|---|")
    for (sub, why), numbers in sorted(skipped.items(), key=lambda kv: -len(kv[1])):
        lines.append(f"| cargo {sub} | {len(numbers)} | {why[:140]} |")
    # `cargo install` of the same text in several jobs
    installs = {}
    for use in uses:
        if use["sub"] == "install":
            for job, step in use["places"]:
                times = [steps.get((n, step)) for n in ([job] if job in jobs else [])]
                for t in times:
                    if t:
                        installs.setdefault(use["text"], []).append(t[2])
    repeated = {k: v for k, v in installs.items() if len(v) > 1}
    lines.append("")
    lines.append(f"`cargo install` commands that several jobs run with the same words: {len(repeated)}; the repeats take "
                 f"{sum(sum(v) - max(v) for v in repeated.values())} s in this run (everything but the longest run of each).")
    for k, v in sorted(repeated.items(), key=lambda kv: -sum(kv[1]))[:8]:
        lines.append(f"  - `{k[:90]}`: {len(v)} jobs, {sum(v)} s")
    with open(os.path.join(out, "overlap.md"), "w") as handle:
        handle.write("\n".join(lines) + "\n")
    for method in ("strict", "any"):
        with open(os.path.join(out, f"savings-{method}.toml"), "w") as handle:
            handle.write(f"# Seconds a shared cache would save per job: identical units only ({method}).\n[saved]\n")
            for job, seconds in sorted(saved[method]["identical"].items()):
                handle.write('"' + job.replace('\\', '\\\\').replace('"', '\\"') + f'" = {round(seconds)}\n')
        with open(os.path.join(out, f"savings-{method}-all.toml"), "w") as handle:
            handle.write(f"# Seconds a shared cache would save per job: all classes ({method}).\n[saved]\n")
            merged = {}
            for c in classes:
                for job, seconds in saved[method][c].items():
                    merged[job] = merged.get(job, 0.0) + seconds
            for job, seconds in sorted(merged.items()):
                handle.write('"' + job.replace('\\', '\\\\').replace('"', '\\"') + f'" = {round(seconds)}\n')
    print("\n".join(lines))


main(sys.argv)
