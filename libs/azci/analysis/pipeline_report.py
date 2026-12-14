#!/usr/bin/env python3
"""The reading of the files of `pipeline_4jobs.sh`. Python 3.9 or later, the standard library only.

    python3 -I pipeline_report.py job <name> <azci json> <exit code> <wall seconds> <hits> <misses> <time -v file>
        one PIPE line for the job and one for each of its steps, from the json that `azci job --json-to` wrote
    python3 -I pipeline_report.py table <folder of the azci json files> [<pipeline-github.json>]
        a markdown table for each of the four jobs: the seconds of each step in each pass, and, when the json of
        `pipeline_github.py` is given, the median of GitHub for the same step
    python3 -I pipeline_report.py rank <folder with the G-<job>.json files> [<folder with the native passes P and H>]
        the steps of each guest job, the slowest first, with their share of the job and, when the native folder is given, the
        ratio of the guest seconds to the native seconds of the same step (the warm pass H, else the plain pass P)
    python3 -I pipeline_report.py costs <pipeline-github.json> <out.toml>
        the cost table of the planner for the four jobs, from the median seconds of GitHub (measured by GitHub, read from its jobs API)
    python3 -I pipeline_report.py calibrate <folder of the azci json files> <plan.json> [<pipeline-github.json> [<plan-lanes.json>]]
        the seconds that `azci plan --json` gives for each of the four jobs (MODEL OUTPUT) beside the seconds measured in the passes
        and the median of GitHub: how far the cost model is from the first real runs. With the plan made with `--lanes builtin`, the
        seconds of that plan (the wasm lane scales the steps that compile) beside the seconds of the guest pass G

The files are named <pass>-<job>.json (the passes P, W, H, AC, AW and G). Every number is measured on the runner that wrote its file, or by
GitHub for the column of GitHub, which says which runs it comes from. Nothing here is a model.
"""
import json
import re
import statistics
import sys
from pathlib import Path

JOBS = ["codegen_linux", "layout_feature_check", "no_std_check", "test_lib_e2e_build"]
NAMES = {
    "codegen_linux": "Generate bindings (Linux)",
    "layout_feature_check": "azul-layout feature sets (printpdf)",
    "no_std_check": "no_std check (azul-css, azul-core)",
    "test_lib_e2e_build": "Workspace E2E scenarios (build the test binary)",
}
PASSES = [
    ("P", "plain"),
    ("W", "wrapper cold"),
    ("H", "wrapper warm"),
    ("AC", "4 jobs at once, cold"),
    ("AW", "4 jobs at once, warm"),
    ("G", "guest"),
]
LABEL_AT = 56


def time_file(path):
    """user, system, peak resident MB and the wall seconds that `/usr/bin/time -v` wrote; empty where the file has no line."""
    out = {}
    try:
        text = Path(path).read_text(errors="replace")
    except OSError:
        return out
    m = re.search(r"Elapsed \(wall clock\) time \(h:mm:ss or m:ss\): ([0-9:.]+)", text)
    if m:
        seconds = 0.0
        for part in m.group(1).split(":"):
            seconds = seconds * 60 + float(part)
        out["wall"] = seconds
    m = re.search(r"User time \(seconds\): ([0-9.]+)", text)
    if m:
        out["user"] = float(m.group(1))
    m = re.search(r"System time \(seconds\): ([0-9.]+)", text)
    if m:
        out["sys"] = float(m.group(1))
    m = re.search(r"Maximum resident set size \(kbytes\): ([0-9]+)", text)
    if m:
        out["peak_mb"] = int(m.group(1)) // 1024
    return out


def short(label):
    label = " ".join(str(label).split())
    return label if len(label) <= LABEL_AT else label[: LABEL_AT - 3] + "..."


def job_lines(name, path, code, wall, hits, misses, timed):
    try:
        data = json.loads(Path(path).read_text())
    except (OSError, ValueError) as why:
        print(f"PIPE {name} exit={code} wall={wall} no json: {why}")
        return
    t = time_file(timed)
    extra = "".join(f" {k}={v:.0f}" if k != "peak_mb" else f" peak_mb={v}" for k, v in t.items() if k != "wall")
    print(
        f"PIPE {name} exit={code} wall={wall} azci_wall={data.get('wall_ms', 0) / 1000:.1f} result={data.get('result')} "
        f"place={data.get('place')} ran={data.get('ran')} hits={hits} misses={misses}{extra}"
    )
    for step in data.get("steps", []):
        seconds = step.get("ms", 0) / 1000
        print(f"PIPE {name} step {step.get('n'):>2} {step.get('state'):<9} {seconds:8.1f} s  {short(step.get('label'))}")
    for blocker in data.get("blockers", [])[:12]:
        print(f"PIPE {name} blocker step {blocker.get('n')}: {short(blocker.get('label'))}: {str(blocker.get('native', ''))[:150]}")


def github_medians(path):
    """job id -> step number and name -> median seconds, and job id -> (median run seconds, runs, the run of the largest)."""
    try:
        data = json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return {}, {}
    steps, jobs = {}, {}
    ids = {name: key for key, name in NAMES.items()}
    for name, rows in data.get("rows", {}).items():
        job = ids.get(name)
        if not job or not rows:
            continue
        per = {}
        for row in rows:
            for step in row.get("steps", []):
                if step.get("seconds") is not None:
                    per.setdefault(step.get("name"), []).append(step["seconds"])
        steps[job] = {step: statistics.median(values) for step, values in per.items()}
        runs = [r["run_s"] for r in rows if r.get("run_s") is not None]
        jobs[job] = (statistics.median(runs), len(runs), data.get("runs", []))
    return steps, jobs


def table(folder, github):
    gh_steps, gh_jobs = github_medians(github) if github else ({}, {})
    folder = Path(folder)
    for job in JOBS:
        present = []
        for key, title in PASSES:
            path = folder / f"{key}-{job}.json"
            if path.is_file():
                try:
                    present.append((key, title, json.loads(path.read_text())))
                except ValueError:
                    pass
        print(f"\n### {job}\n")
        if not present:
            print("no pass wrote a file for this job.\n")
            continue
        head = ["step"] + [f"{key} {title}" for key, title, _ in present] + (["GitHub median"] if job in gh_steps else [])
        print("| " + " | ".join(head) + " |")
        print("|" + "---|" * len(head))
        labels = {}
        for _, _, data in present:
            for step in data.get("steps", []):
                labels.setdefault(step.get("n"), step.get("label"))
        for n in sorted(k for k in labels if k is not None):
            cells = []
            for _, _, data in present:
                found = next((s for s in data.get("steps", []) if s.get("n") == n), None)
                cells.append("" if found is None else (found.get("state", "")[:6] if found.get("ms", 0) == 0 else f"{found['ms'] / 1000:.1f}"))
            gh = ""
            if job in gh_steps:
                label = " ".join(str(labels[n]).split())
                match = next((v for k, v in gh_steps[job].items() if k and (label.startswith(k[:20]) or k.startswith(label[:20]))), None)
                gh = "" if match is None else f"{match:.0f}"
            print(f"| {n} {short(labels[n])} | " + " | ".join(cells) + (f" | {gh} |" if job in gh_steps else " |"))
        totals = [f"{data.get('wall_ms', 0) / 1000:.1f}" for _, _, data in present]
        gh_total = ""
        if job in gh_jobs:
            median, runs, _ = gh_jobs[job]
            gh_total = f" | {median:.0f} ({runs} runs)"
        print("| job, seconds | " + " | ".join(totals) + gh_total + " |")


def plan_seconds(path):
    """job key -> the seconds the plan gives the job (model output). The file is one plan or a list of plans."""
    try:
        data = json.loads(Path(path).read_text())
    except (OSError, ValueError):
        return {}
    plans = data if isinstance(data, list) else [data]
    out = {}
    for plan in plans:
        for job in plan.get("jobs", []):
            key = job.get("id")
            if key in JOBS and job.get("seconds") is not None:
                out[key] = (job["seconds"], job.get("known_cost"))
    return out


def measured(folder, key, job):
    path = Path(folder) / f"{key}-{job}.json"
    try:
        data = json.loads(path.read_text())
    except (OSError, ValueError):
        return None
    # a job that failed or did not run completely is no sample of how long it takes; one that was approximated or assumed is, with its word
    result = data.get("result")
    if result in ("failed", "did not run completely") or not data.get("wall_ms"):
        return None
    return data["wall_ms"] / 1000, result


def calibrate(folder, plan_path, github, lanes_path=None):
    plan = plan_seconds(plan_path)
    lanes = plan_seconds(lanes_path) if lanes_path else {}
    _, gh_jobs = github_medians(github) if github else ({}, {})
    print("| job | plan seconds (MODEL OUTPUT) | cost known | P plain, measured | H wrapper warm, measured | G guest, measured | GitHub median, measured | plan / GitHub | plan / P | plan with lanes (MODEL OUTPUT) | lanes plan / G |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for job in JOBS:
        model, known = plan.get(job, (None, None))
        model_lanes = lanes.get(job, (None, None))[0]
        samples = {key: measured(folder, key, job) for key in ("P", "H", "G")}
        p, h, g = (None if samples[k] is None else samples[k][0] for k in ("P", "H", "G"))
        gh = gh_jobs.get(job, (None,))[0]
        words = sorted({samples[k][1] for k in samples if samples[k] is not None and samples[k][1] != "passed"})

        def cell(value, digits=0):
            return "" if value is None else f"{value:.{digits}f}"

        def ratio(a, b):
            return "" if not a or not b else f"{a / b:.2f}"

        note = f" ({'; '.join(words)})" if words else ""
        print(f"| {job}{note} | {cell(model)} | {'' if known is None else known} | {cell(p)} | {cell(h)} | {cell(g)} | {cell(gh)} | {ratio(model, gh)} | {ratio(model, p)} | {cell(model_lanes)} | {ratio(model_lanes, g)} |")
    print("\nThe plan column is a model (the cost table of the planner); every other number is measured on the runner that wrote it, or by GitHub. "
          "The error of the model is the ratio column; one run is one sample, so read it as a first calibration, not as a fit.")


def costs(github, out_path):
    """The cost table of the planner (the format of costs_from_runs.py) for the four jobs: the median seconds GitHub measured."""
    data = json.loads(Path(github).read_text())
    _, gh_jobs = github_medians(github)
    lines = [
        "# The cost model of the planner for the four jobs of the pipeline run: the median seconds of each in the runs of GitHub Actions that",
        "# pipeline_github.py read (measured by GitHub). Made by pipeline_report.py costs. The planner reads it with --costs.",
        "[meta]",
        f"runs = [{', '.join(str(r) for r in data.get('runs', []))}]",
        f"jobs = {len(gh_jobs)}",
        "partial = 0",
        "",
        "[seconds]",
    ]
    for job in JOBS:
        if job in gh_jobs:
            lines.append(f'"{NAMES[job]}" = {round(gh_jobs[job][0])}')
    Path(out_path).write_text("\n".join(lines) + "\n")
    print(f"{len(gh_jobs)} jobs written to {out_path}")


def rank(guest_folder, native_folder):
    """The ranked list of the steps of each guest job; the ratio to the native step where the same step is in the native folder."""
    for job in JOBS:
        try:
            guest = json.loads((Path(guest_folder) / f"G-{job}.json").read_text())
        except (OSError, ValueError):
            print(f"\n### {job}\n\nno guest json for this job.\n")
            continue
        native = {}
        if native_folder:
            for key in ("H", "P"):
                try:
                    data = json.loads((Path(native_folder) / f"{key}-{job}.json").read_text())
                except (OSError, ValueError):
                    continue
                native = {step.get("n"): step.get("ms", 0) / 1000 for step in data.get("steps", [])}
                break
        steps = [s for s in guest.get("steps", []) if s.get("ms", 0) > 0]
        total = sum(s["ms"] for s in steps) or 1
        print(f"\n### {job} (guest, steps by seconds; result {guest.get('result')})\n")
        print("| rank | step | state | guest seconds | share of the job | native seconds | guest / native |")
        print("|---|---|---|---|---|---|---|")
        for rank_no, step in enumerate(sorted(steps, key=lambda s: -s["ms"]), 1):
            seconds = step["ms"] / 1000
            nat = native.get(step.get("n"))
            ratio = "" if not nat else f"{seconds / nat:.1f}"
            print(f"| {rank_no} | {step.get('n')} {short(step.get('label'))} | {step.get('state')} | {seconds:.1f} | {100 * step['ms'] / total:.0f} % | {'' if nat is None else f'{nat:.1f}'} | {ratio} |")


def main(argv):
    if len(argv) >= 8 and argv[0] == "job":
        job_lines(argv[1], argv[2], argv[3], argv[4], argv[5], argv[6], argv[7])
    elif len(argv) >= 2 and argv[0] == "table":
        table(argv[1], argv[2] if len(argv) > 2 else None)
    elif len(argv) >= 2 and argv[0] == "rank":
        rank(argv[1], argv[2] if len(argv) > 2 else None)
    elif len(argv) >= 3 and argv[0] == "costs":
        costs(argv[1], argv[2])
    elif len(argv) >= 3 and argv[0] == "calibrate":
        calibrate(argv[1], argv[2], argv[3] if len(argv) > 3 else None, argv[4] if len(argv) > 4 else None)
    else:
        raise SystemExit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
