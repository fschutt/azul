#!/usr/bin/env python3
"""Starts a module of 20 MB twice with one cache folder: the first start detects its features, the second may remember them.
Prints the two times and MEASURE second_over_first_percent. A build with the patch needs about a tenth of the first time for the second start,
a build without it about a third."""
import os, pathlib, subprocess, sys, time

case, work, wasmer = pathlib.Path(os.environ["AZCI_CASE"]), pathlib.Path(os.environ["AZCI_WORK"]), os.environ["AZCI_WASMER"]
module = work / "big.wasm"
subprocess.run([sys.executable, "-I", str(case / "features-big.py"), "4000", "1700", str(module)], check=True)
print("module: %.1f MB" % (module.stat().st_size / 1048576))
cache = work / "cache"
cache.mkdir()
env = dict(os.environ, WASMER_CACHE_DIR=str(cache))


def start():
    t = time.perf_counter()
    r = subprocess.run([wasmer, "run", "--singlepass", str(module), "--invoke", "go"], env=env, capture_output=True, text=True, timeout=300)
    ms = (time.perf_counter() - t) * 1000
    last = r.stdout.strip().splitlines()[-1] if r.stdout.strip() else "no output"
    return ms, r.returncode, last


a, ca, ra = start()
b, cb, rb = start()
print("first start %.0f ms (exit %d, result %s)" % (a, ca, ra))
print("second start %.0f ms (exit %d, result %s)" % (b, cb, rb))
print("MEASURE second_over_first_percent %.1f" % (100 * b / a))
sys.exit(0 if ca == 0 and cb == 0 and ra == "42" and rb == "42" else 1)
