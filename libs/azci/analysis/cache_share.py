#!/usr/bin/env python3
"""How much of the compile work is a repeat that a compile cache would hit.

    python3 -I cache_share.py <records.jsonl> [<records.jsonl> ...] --out <folder> [--repo <git dir> --commit <sha> --pairs N]

Each records file is the AZCI_RUSTC_MEASURE output of a run: one line per rustc call (the crate, the version, the kind,
`-C extra-filename`, the files it reads, the label of the cargo command, the wall time). A unit is the same call when
its crate, package, version, kind, extra-filename, profile, target, flags and the files it reads are the same.
That is what cargo hashes into `extra-filename`, and the cache key of `rustc_cache.rs` adds the digests of the sources.

1. Repeats within one run: a unit that more than one cargo command (job) compiles. The first pays, the others hit.
2. Two consecutive commits: the files that changed make the packages that changed; their units miss, and so does every unit
   that reads one of them (the key holds the digest of each file a unit reads). All other units hit. The units are the
   ones of the records (the graph of the measured commit). With --repo, --commit and --pairs N, the last N pairs of
   consecutive commits before <commit> are taken.

Cached are the calls of a `lib` or `rlib` crate. A build script, a proc-macro, a binary, a test harness and a crate with a
`cdylib` or `staticlib` output are compiled again (rustc_cache.rs). Writes cache_share.json and cache_share.md.
"""
import json
import os
import re
import subprocess
import sys

CACHEABLE = ("lib", "rlib")


def read_records(paths):
    rows = []
    for path in paths:
        with open(path, encoding="utf-8") as handle:
            for line in handle:
                line = line.strip()
                if not line:
                    continue
                try:
                    row = json.loads(line)
                except ValueError:
                    continue
                if row.get("exit") != 0 or not row.get("crate"):
                    continue
                rows.append(row)
    return rows


def key_of(row):
    return json.dumps(
        [row.get("crate"), row.get("package"), row.get("version"), row.get("kind"), row.get("extra"), row.get("profile"),
         row.get("target"), row.get("opt"), row.get("debuginfo"), row.get("lto"), row.get("cgu"), row.get("emit"),
         sorted(row.get("externs") or [])],
        separators=(",", ":"),
    )


def cacheable(row):
    return row.get("kind") in CACHEABLE


def within_run(rows):
    """Per label and in all: calls and seconds, the repeats, and the repeats that the cache takes."""
    seen = set()
    labels = {}
    order = []
    for row in rows:
        label = row.get("label", "")
        if label not in labels:
            labels[label] = {"calls": 0, "ms": 0, "repeat_calls": 0, "repeat_ms": 0, "cache_calls": 0, "cache_ms": 0, "cacheable_calls": 0, "cacheable_ms": 0}
            order.append(label)
        entry = labels[label]
        ms = row.get("wall_ms") or 0
        key = key_of(row)
        entry["calls"] += 1
        entry["ms"] += ms
        if cacheable(row):
            entry["cacheable_calls"] += 1
            entry["cacheable_ms"] += ms
        if key in seen:
            entry["repeat_calls"] += 1
            entry["repeat_ms"] += ms
            if cacheable(row):
                entry["cache_calls"] += 1
                entry["cache_ms"] += ms
        seen.add(key)
    total = {k: sum(labels[l][k] for l in order) for k in next(iter(labels.values()))} if labels else {}
    return order, labels, total


def units_graph(rows):
    """Units by key with their package, and the units each one reads."""
    by_stem = {}
    for row in rows:
        stem = "lib%s%s" % (row.get("crate"), row.get("extra") or "")
        by_stem.setdefault((row.get("label", ""), stem), key_of(row))
    units = {}
    for row in rows:
        key = key_of(row)
        entry = units.setdefault(key, {"package": row.get("package"), "kind": row.get("kind"), "ms": 0, "calls": 0, "reads": set(), "cacheable": cacheable(row)})
        entry["ms"] += row.get("wall_ms") or 0
        entry["calls"] += 1
        for ext in row.get("externs") or []:
            target = by_stem.get((row.get("label", ""), ext))
            if target:
                entry["reads"].add(target)
    return units


def closure_misses(units, changed_packages, everything):
    """The units that miss: those of a changed package and every unit that reads one that misses."""
    if everything:
        return set(units)
    miss = {key for key, u in units.items() if u["package"] in changed_packages}
    readers = {}
    for key, u in units.items():
        for target in u["reads"]:
            readers.setdefault(target, set()).add(key)
    todo = list(miss)
    while todo:
        key = todo.pop()
        for reader in readers.get(key, ()):
            if reader not in miss:
                miss.add(reader)
                todo.append(reader)
    return miss


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True, check=False).stdout


def package_dirs(repo, commit):
    """Directory -> package name, from the Cargo.toml files of a commit."""
    out = {}
    for path in git(repo, "ls-tree", "-r", "--name-only", commit).splitlines():
        if not path.endswith("Cargo.toml"):
            continue
        text = git(repo, "show", "%s:%s" % (commit, path))
        match = re.search(r"(?ms)^\[package\].*?^name\s*=\s*\"([^\"]+)\"", text)
        if match:
            out[os.path.dirname(path)] = match.group(1)
    return out


GLOBAL = re.compile(r"^(Cargo\.lock|Cargo\.toml|\.cargo/.*|rust-toolchain(\.toml)?)$")


def changed_of(repo, old, new, dirs):
    """The packages a pair of commits changes, and whether something global (the lock file, the toolchain) changed."""
    packages, outside, everything = set(), 0, False
    for path in git(repo, "diff", "--name-only", old, new).splitlines():
        if GLOBAL.match(path):
            everything = True
            continue
        folder = os.path.dirname(path)
        while True:
            if folder in dirs:
                packages.add(dirs[folder])
                break
            if not folder:
                outside += 1
                break
            folder = os.path.dirname(folder)
    return packages, outside, everything


def percentile(values, share):
    values = sorted(values)
    if not values:
        return 0.0
    return values[min(len(values) - 1, int(round(share * (len(values) - 1))))]


def main(argv):
    args = argv[1:]
    out, repo, commit, pairs = None, None, None, 100
    files = []
    while args:
        arg = args.pop(0)
        if arg == "--out":
            out = args.pop(0)
        elif arg == "--repo":
            repo = args.pop(0)
        elif arg == "--commit":
            commit = args.pop(0)
        elif arg == "--pairs":
            pairs = int(args.pop(0))
        else:
            files.append(arg)
    if not files or not out:
        print(__doc__)
        return 2
    rows = read_records(files)
    order, labels, total = within_run(rows)
    result = {"files": [os.path.basename(f) for f in files], "calls": len(rows), "within_run": {"labels": labels, "total": total}}

    lines = ["# Share of the compile work that a cache hits", "",
             "Records: %s (%d calls that exited with 0)." % (", ".join(result["files"]), len(rows)), "",
             "## Repeats within one run", "",
             "The first compile of a unit pays, the others hit. `cacheable` is a `lib` or `rlib` crate.", "",
             "| cargo command | calls | rustc s | repeat calls | repeat s | cacheable repeat calls | cacheable repeat s |", "|---|---:|---:|---:|---:|---:|---:|"]
    for label in order + ["all"]:
        e = labels[label] if label != "all" else total
        lines.append("| %s | %d | %.0f | %d | %.0f | %d | %.0f |" % (label, e["calls"], e["ms"] / 1000, e["repeat_calls"], e["repeat_ms"] / 1000, e["cache_calls"], e["cache_ms"] / 1000))
    if total.get("calls"):
        t = total
        shares = {
            "repeat_calls": t["repeat_calls"] / t["calls"], "repeat_seconds": t["repeat_ms"] / max(1, t["ms"]),
            "cache_calls": t["cache_calls"] / t["calls"], "cache_seconds": t["cache_ms"] / max(1, t["ms"]),
        }
        result["within_run"]["shares"] = shares
        lines += ["", "Of all calls %.1f percent are repeats (%.1f percent of the rustc seconds). The cache takes %.1f percent of the calls and %.1f percent of the rustc seconds." % (
            100 * shares["repeat_calls"], 100 * shares["repeat_seconds"], 100 * shares["cache_calls"], 100 * shares["cache_seconds"])]

    if repo and commit:
        units = units_graph(rows)
        all_ms = sum(u["ms"] for u in units.values())
        all_cache_ms = sum(u["ms"] for u in units.values() if u["cacheable"])
        all_calls = sum(u["calls"] for u in units.values())
        history = git(repo, "rev-list", "--first-parent", "-n", str(pairs + 1), commit).split()
        history.reverse()
        dirs = package_dirs(repo, commit)
        rows_out = []
        for old, new in zip(history, history[1:]):
            packages, outside, everything = changed_of(repo, old, new, dirs)
            miss = closure_misses(units, packages, everything)
            hit_calls = sum(u["calls"] for k, u in units.items() if k not in miss)
            hit_ms = sum(u["ms"] for k, u in units.items() if k not in miss)
            cache_hit_ms = sum(u["ms"] for k, u in units.items() if k not in miss and u["cacheable"])
            cache_hit_calls = sum(u["calls"] for k, u in units.items() if k not in miss and u["cacheable"])
            rows_out.append({"old": old[:10], "new": new[:10], "packages": sorted(packages), "outside": outside, "global": everything,
                             "units_missing": len(miss), "hit_calls": hit_calls / max(1, all_calls), "hit_seconds": hit_ms / max(1, all_ms),
                             "cache_hit_calls": cache_hit_calls / max(1, all_calls), "cache_hit_seconds": cache_hit_ms / max(1, all_ms)})
        result["pairs"] = rows_out
        result["units"] = len(units)
        result["all_seconds"] = all_ms / 1000
        result["cacheable_seconds"] = all_cache_ms / 1000
        sample = [r["cache_hit_seconds"] for r in rows_out]
        small = [r["cache_hit_seconds"] for r in rows_out if not r["global"] and len(r["packages"]) <= 3]
        summary = {
            "pairs": len(rows_out), "global_pairs": sum(1 for r in rows_out if r["global"]),
            "median": percentile(sample, 0.5), "p25": percentile(sample, 0.25), "p75": percentile(sample, 0.75), "mean": sum(sample) / max(1, len(sample)),
            "small_pairs": len(small), "small_median": percentile(small, 0.5), "small_mean": sum(small) / max(1, len(small)),
            "no_package_pairs": sum(1 for r in rows_out if not r["packages"] and not r["global"]),
        }
        result["pairs_summary"] = summary
        lines += ["", "## Two consecutive commits", "",
                  "The last %d pairs of consecutive commits before %s (first parent). The units are the graph of the records (%d units, %.0f rustc s, of which %.0f s in cacheable crates)." % (
                      len(rows_out), commit[:10], len(units), all_ms / 1000, all_cache_ms / 1000), "",
                  "Share of the rustc seconds that hit (a unit hits if neither its package nor anything it reads changed, and its crate is cacheable):", "",
                  "| | pairs | median | mean | p25 | p75 |", "|---|---:|---:|---:|---:|---:|",
                  "| all pairs | %d | %.1f %% | %.1f %% | %.1f %% | %.1f %% |" % (summary["pairs"], 100 * summary["median"], 100 * summary["mean"], 100 * summary["p25"], 100 * summary["p75"]),
                  "| at most 3 packages changed, no global file | %d | %.1f %% | %.1f %% | | |" % (summary["small_pairs"], 100 * summary["small_median"], 100 * summary["small_mean"]),
                  "", "%d pairs change the lock file, the root Cargo.toml or the toolchain (everything misses); %d pairs change no package (docs, workflows, scripts: everything hits)." % (summary["global_pairs"], summary["no_package_pairs"]), "",
                  "| pair | packages changed | units that miss | calls that hit | rustc s that hit | of those, cacheable |", "|---|---|---:|---:|---:|---:|"]
        for r in rows_out[-30:]:
            names = ", ".join(r["packages"][:4]) + (" ..." if len(r["packages"]) > 4 else "") if r["packages"] else ("global" if r["global"] else "none")
            lines.append("| %s..%s | %s | %d | %.1f %% | %.1f %% | %.1f %% |" % (r["old"], r["new"], names, r["units_missing"], 100 * r["hit_calls"], 100 * r["hit_seconds"], 100 * r["cache_hit_seconds"]))
    os.makedirs(out, exist_ok=True)
    with open(os.path.join(out, "cache_share.json"), "w", encoding="utf-8") as handle:
        json.dump(result, handle, indent=1, sort_keys=True)
    with open(os.path.join(out, "cache_share.md"), "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")
    print("\n".join(lines))
    return 0


sys.exit(main(sys.argv))
