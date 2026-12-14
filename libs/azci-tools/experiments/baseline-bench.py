#!/usr/bin/env python3
"""baseline-bench.py <wasmer> <dl dir> <data dir> <home dir> <compile.tsv> <rel.tsv> <repeats> <budget seconds> <reference baseline> <baseline>...

The speed part of baseline-bench.sh. For every module and every baseline it makes a Wasmer folder of its own (WASMER_DIR) that holds the artifact of that baseline under
the name that the engine looks up for the module, then runs the same fixed work with each of them, in rounds. One round runs every module with every baseline once, and
the order of the baselines turns by one place in each round, so a slow minute on the runner does not fall on one baseline. Round 0 is a warm-up and is not counted.

  compile.tsv  module, baseline, seconds, peak MB, exit code, artifact path, artifact size (written by baseline-bench.sh)
  rel.tsv      module, the path of the cache file under WASMER_DIR
The work of a module is a list of commands that run in the package <dl dir>/<module>.webc with <data dir> mounted as /w. The time of a module is the sum of the wall times of
its commands. Its start is one command that does nothing (`--version`). The output of the work is hashed too: the lines of the work that begin with "T " are timings and
are left out. An artifact whose bytes were different after the runs was rewritten by the engine, which means the engine did not use it.

Prints RESULT lines: per module and baseline the median, the smallest and the largest time, the quartiles, the start, the artifact size and the compile time, and the ratio
to the reference baseline; then one line per module on whether the output was the same for every baseline. "Measurable" means that the quartile ranges of the two do not overlap.
"""
import hashlib
import json
import os
import pathlib
import shutil
import statistics
import subprocess
import sys
import time

wasmer, dl, data, home, compile_tsv, rel_tsv, repeats, budget, reference, *baselines = sys.argv[1:]
repeats, budget = int(repeats), float(budget)
dl, data, home = pathlib.Path(dl), pathlib.Path(data), pathlib.Path(home)
deadline = time.monotonic() + budget

# module -> the commands of its work: (entry point, arguments)
WORK = {
    "python": [("python", ["/w/bench.py"])],
    "gzip": [("gzip", ["-6", "-c", "/w/data.txt"])],
    "coreutils": [("sha512sum", ["/w/data.txt"]), ("sort", ["/w/data.txt"])],
}
START = {"python": ("python", ["--version"]), "gzip": ("gzip", ["--version"]), "coreutils": ("echo", ["ok"])}


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def command(module, entry, args):
    return [wasmer, "run", "--cranelift", "--volume", "%s:/w" % data, str(dl / (module + ".webc")), "--entrypoint", entry, "--"] + args


def run(module, baseline, entry, args):
    env = dict(os.environ, WASMER_DIR=str(home / module / baseline))
    t0 = time.perf_counter()
    p = subprocess.run(command(module, entry, args), env=env, capture_output=True, timeout=900)
    wall = time.perf_counter() - t0
    out = b"".join(l for l in p.stdout.splitlines(keepends=True) if not l.startswith(b"T "))
    inner = None
    for l in p.stdout.splitlines():
        if l.startswith(b"T total "):
            inner = float(l.split()[2])
    return wall, p.returncode, hashlib.sha256(out).hexdigest()[:16], inner, p.stderr[-300:].decode("utf-8", "replace")


compiled = {}
for line in open(compile_tsv).read().splitlines():
    module, baseline, seconds, peak, code, path, size = line.split("\t")
    compiled[(module, baseline)] = {"seconds": float(seconds), "peak": peak, "exit": code, "path": path, "size": int(size)}
rel = dict(l.split("\t") for l in open(rel_tsv).read().splitlines())
modules = [m for m in WORK if m in rel and all(compiled.get((m, b), {}).get("exit") == "0" for b in baselines)]
for m in WORK:
    if m not in modules:
        print("RESULT | speed | %s | not measured: no artifact for every baseline, or the cache path of the module was not found" % m)

before = {}


def bins(m, b):
    return sum(1 for _ in (home / m / b).rglob("*.bin"))


for m in modules:
    for b in baselines:
        target = home / m / b / rel[m]
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(compiled[(m, b)]["path"], target)
        before[(m, b)] = sha256(target)

times, starts, inners, outputs, errors = {}, {}, {}, {}, {}
rounds_done = 0
for r in range(repeats + 1):
    if time.monotonic() > deadline:
        print("RESULT | speed | budget of %d s used up after %d rounds" % (budget, rounds_done))
        break
    order = baselines[r % len(baselines):] + baselines[: r % len(baselines)]
    for m in modules:
        for b in order:
            total, code, digest, inner_sum = 0.0, 0, [], 0.0
            for entry, args in WORK[m]:
                wall, rc, d, inner, err = run(m, b, entry, args)
                total += wall
                code = code or rc
                digest.append(d)
                if inner is not None:
                    inner_sum += inner
                if rc:
                    errors[(m, b)] = err
            swall, src, _, _, _ = run(m, b, *START[m])
            outputs.setdefault((m, b), set()).add((code, tuple(digest)))
            if r > 0:
                times.setdefault((m, b), []).append(total)
                starts.setdefault((m, b), []).append(swall)
                if inner_sum:
                    inners.setdefault((m, b), []).append(inner_sum)
    if r > 0:
        rounds_done = r
    print("round %d of %d done" % (r, repeats), flush=True)


def stats(xs):
    xs = sorted(xs)
    q = statistics.quantiles(xs, n=4, method="inclusive") if len(xs) >= 3 else [xs[0], xs[0], xs[-1]]
    return statistics.median(xs), xs[0], xs[-1], q[0], q[2]


print("| module | baseline | artifact bytes | compile s (peak MB) | work median s | min | max | q1-q3 | start median s | vs %s | verdict |" % reference)
for m in modules:
    ref = stats(times[(m, reference)]) if (m, reference) in times else None
    for b in baselines:
        if (m, b) not in times:
            continue
        med, lo, hi, q1, q3 = stats(times[(m, b)])
        st = statistics.median(starts[(m, b)])
        c = compiled[(m, b)]
        ratio, verdict = "-", "reference"
        if ref and b != reference:
            ratio = "%.3f" % (ref[0] / med)
            if q3 < ref[3]:
                verdict = "faster, measurable"
            elif q1 > ref[4]:
                verdict = "slower, measurable"
            else:
                verdict = "no measurable difference"
        print("| %s | %s | %d | %.0f (%s) | %.3f | %.3f | %.3f | %.3f-%.3f | %.3f | %s | %s |" % (m, b, c["size"], c["seconds"], c["peak"], med, lo, hi, q1, q3, st, ratio, verdict))
        print("RESULT | speed | %s | %s | n=%d | median %.3f s | min %.3f | max %.3f | q1-q3 %.3f-%.3f | start %.3f s | %s" % (m, b, len(times[(m, b)]), med, lo, hi, q1, q3, st, verdict))
        if (m, b) in inners:
            print("RESULT | speed | %s | %s | inside python, sum of the timed sections: median %.3f s, min %.3f, max %.3f" % (m, b, *stats(inners[(m, b)])[:3]))
for m in modules:
    seen = set()
    for b in baselines:
        seen |= outputs.get((m, b), set())
    print("RESULT | output | %s | %s | %d distinct (exit code, output hash) over %d baselines and all rounds" % (m, "identical for every baseline" if len(seen) == 1 else "DIFFERENT", len(seen), len(baselines)))
for key, err in sorted(errors.items()):
    print("RESULT | speed | %s | %s | a command failed: %s" % (key[0], key[1], err.replace("\n", " ")[:200]))
for (m, b), digest in sorted(before.items()):
    now = sha256(home / m / b / rel[m])
    n = bins(m, b)
    print("RESULT | cache file | %s | %s | %s after the runs; %d .bin file%s in the folder%s" % (
        m, b, "unchanged (the engine used the artifact)" if now == digest else "REWRITTEN (the engine did not use the artifact)", n, "" if n == 1 else "s",
        "" if n == 1 else ": THE WORK STARTS A MODULE THAT THE ARTIFACT DOES NOT COVER, the numbers of this module say nothing about the baseline"))
