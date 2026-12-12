#!/usr/bin/env python3
"""Where the time of the language jobs of a run went: toolchain setup, fetch, compile, test or run.

    python3 -I language_split.py <rust-run-<id>.json> <folder with the logs of the E2E jobs> [out.md]

The run JSON is `gh run view <id> --json jobs`. The logs are those of the `AZ_E2E` jobs
(`gh api --allow-escape-sequences repos/<o>/<r>/actions/jobs/<job id>/logs`), one file per job, whose name
starts with the job id. Both tables are estimates made from step names and from the `>>> [lang] running...`
lines of the language board, as the document says.

Table A: the language board of the E2E jobs. One job runs several languages one after the other; the
lines `>>> [lang] running...` have a timestamp, so the seconds of a language are the seconds to the next line.
Nothing is printed between the lines, so compile and run of one language cannot be told apart: the slice is
"compile + test". The steps of the job that name one language (`Set up Kotlin`) are that language's setup. The
steps all languages share (checkout, Rust, packages, the download of the DLL, the uploads) are divided equally.

Table B: the other jobs that build or test a binding, with every step put in a class by its name.
"""
import json
import os
import re
import sys
from datetime import datetime

LANGUAGES = ["python", "c", "cpp", "rust", "csharp", "java", "kotlin", "lua", "ruby", "node", "ocaml", "zig", "go",
             "pascal", "scala", "fortran", "haskell", "d", "crystal", "swift"]
NAMES = {"python": "Python", "c": "C", "cpp": "C++", "rust": "Rust", "csharp": "C#", "java": "Java", "kotlin": "Kotlin",
         "lua": "Lua", "ruby": "Ruby", "node": "JS (node)", "ocaml": "OCaml", "zig": "Zig", "go": "Go", "pascal": "Pascal",
         "scala": "Scala", "fortran": "Fortran", "haskell": "Haskell", "d": "D", "crystal": "Crystal", "swift": "Swift"}
# The steps that name one language: their seconds are that language's own setup (or fetch).
OWN = {
    "haskell": ["Set up Haskell"], "kotlin": ["Set up Kotlin"], "java": ["Set up JDK"], "scala": ["Set up Scala"],
    "csharp": ["Set up .NET"], "ocaml": ["Set up OCaml", "Install OCaml FFI"], "python": ["Set up Python"],
    "node": ["Set up Node"], "ruby": ["Set up Ruby"], "go": ["Set up Go"], "zig": ["Set up Zig", "Ensure zig"],
    "nim": ["Set up Nim"], "d": ["Set up D"], "crystal": ["Set up Crystal"], "swift": ["Set up Swift"],
}
FETCH_OWN = ("Install OCaml FFI",)
SHARED_SETUP = re.compile(r"^(Set up job|Checkout repository|Install Rust|Rust build cache|Install dependencies|Install MinGW)")
SHARED_FETCH = re.compile(r"^(Download prebuilt|Place DLL|Cache the generated|Resolve dynamic)")
SHARED_RETURN = re.compile(r"^(Upload|Post |Complete job)")


def when(text):
    return datetime.fromisoformat(text.replace("Z", "+00:00"))


def seconds(step):
    if not step.get("startedAt", "").startswith("20") or not step.get("completedAt", "").startswith("20"):
        return 0
    return round((when(step["completedAt"]) - when(step["startedAt"])).total_seconds())


MARK = re.compile(r"^﻿?(\d{4}-\d\d-\d\dT[\d:.]+)Z >>> \[([A-Za-z0-9+#_-]+)\] running")


def markers(path):
    out = []
    for line in open(path, errors="replace"):
        found = MARK.match(line)
        if found:
            out.append((datetime.fromisoformat(found.group(1)[:26]), found.group(2)))
    return out


# Table B: a step is put in a class by its name. The first pattern that fits wins.
CLASSES = [
    ("setup", re.compile(r"^(Set up|Run actions/setup|Run actions/checkout|Checkout|Install Rust|Run dtolnay|Free disk|Install (dependencies|system|cross|MinGW|toolchain|Miri|cargo)|Run nttld|Run .*/setup-)", re.I)),
    ("fetch", re.compile(r"^(Download|Run actions/download|Run actions/cache|Restore|Fetch|Place DLL|Install (OCaml FFI|packages|npm|pip|gems)|npm ci|pip install)", re.I)),
    ("return", re.compile(r"^(Upload|Run actions/upload|Post |Complete job|Save|Publish)", re.I)),
    ("compile", re.compile(r"(^Build|^Compile|compile|^Generate|^Check|^Cross|^cargo|maturin|cibuildwheel|wheel|^Run cargo build)", re.I)),
]


def klass(name):
    for label, pattern in CLASSES:
        if pattern.search(name):
            return label
    return "test"


def split_job(job):
    totals = {"setup": 0, "fetch": 0, "compile": 0, "test": 0, "return": 0}
    skipped = 0
    for step in job.get("steps", []):
        if step.get("conclusion") == "skipped":
            skipped += 1
            continue
        totals[klass(step["name"])] += seconds(step)
    return totals, skipped


def board(jobs, logs):
    by_id = {}
    for name in os.listdir(logs):
        by_id[name.split("-", 1)[0]] = os.path.join(logs, name)
    rows = []
    for job in jobs:
        if not job["name"].startswith("AZ_E2E") or job.get("conclusion") == "skipped":
            continue
        path = by_id.get(str(job["databaseId"]))
        if not path:
            continue
        match = re.match(r"AZ_E2E (\S+) \((.+)\)", job["name"])
        family, os_name = match.group(1), match.group(2)
        steps = {s["name"]: s for s in job["steps"]}
        board_step = next((s for n, s in steps.items() if n.startswith("Language binding board")), None)
        marks = markers(path)
        if not board_step or not marks:
            continue
        end = when(board_step["completedAt"]).replace(tzinfo=None)
        slices = {}
        for index, (time, lang) in enumerate(marks):
            stop = marks[index + 1][0] if index + 1 < len(marks) else end
            slices[lang] = max(0, round((stop - time.replace(tzinfo=None)).total_seconds()))
        langs = list(slices)
        shared = {"setup": 0, "fetch": 0, "return": 0}
        own = {lang: {"setup": 0, "fetch": 0, "ran_steps": 0, "skipped_steps": 0} for lang in langs}
        used = set()
        for name, step in steps.items():
            for lang in langs:
                if any(name.startswith(prefix) for prefix in OWN.get(lang, [])):
                    kind = "fetch" if name.startswith(FETCH_OWN) else "setup"
                    if step.get("conclusion") == "skipped":
                        own[lang]["skipped_steps"] += 1
                    else:
                        own[lang][kind] += seconds(step)
                        own[lang]["ran_steps"] += 1
                    used.add(name)
        for name, step in steps.items():
            if name in used or step.get("conclusion") == "skipped":
                continue
            if SHARED_SETUP.match(name):
                shared["setup"] += seconds(step)
            elif SHARED_FETCH.match(name):
                shared["fetch"] += seconds(step)
            elif SHARED_RETURN.match(name):
                shared["return"] += seconds(step)
        for lang in langs:
            rows.append({
                "lang": lang, "os": os_name, "family": family, "job": job["name"], "slice": slices[lang],
                "setup": own[lang]["setup"], "fetch": own[lang]["fetch"],
                "shared_setup": shared["setup"] / len(langs), "shared_fetch": shared["fetch"] / len(langs),
                "shared_return": shared["return"] / len(langs), "languages_in_job": len(langs),
                "skipped_steps": own[lang]["skipped_steps"], "ran_steps": own[lang]["ran_steps"],
                "conclusion": job.get("conclusion"),
            })
    return rows


def table_a(rows):
    out = ["| language | system | job | setup own | shared setup (share) | fetch | compile + test (slice) | total | note |",
           "|---|---|---|---:|---:|---:|---:|---:|---|"]
    wanted = [r for r in rows if r["lang"] in LANGUAGES]
    order = {lang: i for i, lang in enumerate(LANGUAGES)}
    for r in sorted(wanted, key=lambda r: (order[r["lang"]], r["os"])):
        fetch = r["fetch"] + r["shared_fetch"]
        total = r["setup"] + r["shared_setup"] + fetch + r["slice"] + r["shared_return"]
        note = []
        if r["lang"] in OWN and r["ran_steps"] == 0:
            note.append("its setup step was skipped in this run (or the toolchain comes with the image)")
        if r["lang"] not in OWN:
            note.append("no setup step of its own: its tools come with the image or the shared package step")
        if r["slice"] == 0:
            note.append("slice 0 s: the board skipped it on this system, or it failed at once")
        if r["conclusion"] != "success":
            note.append(r["conclusion"] or "")
        out.append(f"| {NAMES[r['lang']]} | {r['os']} | {r['family']} | {r['setup']} s | {r['shared_setup']:.0f} s | "
                   f"{fetch:.0f} s | {r['slice']} s | {total:.0f} s | {'; '.join(note)} |")
    return "\n".join(out)


def summary_a(rows):
    out = ["| language | setup own | shared setup | fetch | compile + test | share of setup + fetch in the language's time |",
           "|---|---:|---:|---:|---:|---:|"]
    for lang in LANGUAGES:
        mine = [r for r in rows if r["lang"] == lang]
        if not mine:
            out.append(f"| {NAMES[lang]} | not in the board of this run | | | | |")
            continue
        n = len(mine)
        setup = sum(r["setup"] for r in mine) / n
        shared = sum(r["shared_setup"] for r in mine) / n
        fetch = sum(r["fetch"] + r["shared_fetch"] for r in mine) / n
        run = sum(r["slice"] for r in mine) / n
        total = setup + shared + fetch + run
        out.append(f"| {NAMES[lang]} | {setup:.0f} s | {shared:.0f} s | {fetch:.0f} s | {run:.0f} s | {(setup + shared + fetch) / total * 100 if total else 0:.0f} % |")
    return "\n".join(out)


GROUPS = [
    ("Python", ["Build Python extension (", "PyPI (", "Verify documented install (pypi"]),
    ("Python, C, C++, Rust", ["Export-Code E2E"]),
    ("C", ["C FFI Compile (", "Sanitizers (C examples)", "FFI Safety Tests ("]),
    ("Java, Kotlin", ["Maven Central", "Verify documented install (maven"]),
    ("C#", ["NuGet", "Verify documented install (nuget"]),
    ("Ruby", ["RubyGems"]),
    ("JS (node)", ["npm (node", "Verify documented install (npm"]),
    ("Zig, Go, OCaml, Ruby, Lua, node (syntax check)", ["Compile-check the generated bindings"]),
    ("all bindings", ["Generate bindings (", "Build libazul (linux, shared"]),
]


def table_b(jobs):
    out = ["| languages | job | wall | setup | fetch | compile | test or run | return | steps skipped |",
           "|---|---|---:|---:|---:|---:|---:|---:|---:|"]
    for label, prefixes in GROUPS:
        for job in jobs:
            if job.get("conclusion") in (None, "skipped") or not any(job["name"].startswith(p) for p in prefixes):
                continue
            totals, skipped = split_job(job)
            wall = round((when(job["completedAt"]) - when(job["startedAt"])).total_seconds())
            out.append(f"| {label} | {job['name']} | {wall} s | {totals['setup']} s | {totals['fetch']} s | {totals['compile']} s | "
                       f"{totals['test']} s | {totals['return']} s | {skipped} |")
    return "\n".join(out)


def main(argv):
    if len(argv) < 3:
        sys.exit(__doc__)
    data = json.load(open(argv[1]))
    rows = board(data["jobs"], argv[2])
    text = ("### A. The language board of the E2E jobs, per language and system\n\n" + table_a(rows)
            + "\n\n### A2. The same, one line per language (mean over the systems it ran on)\n\n" + summary_a(rows)
            + "\n\n### B. The other jobs that build or test a binding\n\n" + table_b(data["jobs"]) + "\n")
    if len(argv) > 3:
        open(argv[3], "w").write(text)
    print(text)


main(sys.argv)
