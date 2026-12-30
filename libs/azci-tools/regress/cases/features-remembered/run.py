#!/usr/bin/env python3
"""Starts a module of 20 MB three times with one cache folder. The first start compiles it and detects its features, the second may remember them, and
before the third the remembered features are taken away, so it detects them again. The second and the third load the same compiled module.
Prints the three times and MEASURE second_over_third_percent: 100 for a build without the patch, because it detects the features each time. It also looks for the file that remembers the features, where the hardened form of the patch puts it:
<cache dir>/features/v1-<version of wasmer>/<sha256 of the module, upper case>.txt, thirteen characters 0 or 1. The line `features file found in
features/v1-<version>` is printed when that file is there, and `no features file in features/v1-<version>` with the list of the cache folder when it is not (stock Wasmer writes none)."""
import hashlib, os, pathlib, re, subprocess, sys, time

case, work, wasmer = pathlib.Path(os.environ["AZCI_CASE"]), pathlib.Path(os.environ["AZCI_WORK"]), os.environ["AZCI_WASMER"]
module = work / "big.wasm"
subprocess.run([sys.executable, "-I", str(case / "features-big.py"), "4000", "1700", str(module)], check=True)
print("module: %.1f MB" % (module.stat().st_size / 1048576))
cache = work / "cache"
cache.mkdir()
env = dict(os.environ, WASMER_CACHE_DIR=str(cache))


def start():
    t = time.perf_counter()
    r = subprocess.run([wasmer, "run", "--cranelift", str(module), "--invoke", "go"], env=env, capture_output=True, text=True, timeout=300)
    ms = (time.perf_counter() - t) * 1000
    last = r.stdout.strip().splitlines()[-1] if r.stdout.strip() else "no output"
    return ms, r.returncode, last


a, ca, ra = start()
sha = hashlib.sha256(module.read_bytes()).hexdigest().upper()
b, cb, rb = start()
print("first start %.0f ms (exit %d, result %s)" % (a, ca, ra))
print("second start %.0f ms (exit %d, result %s)" % (b, cb, rb))
version = re.search(r"(\d+\.\d+\.\d+\S*)", subprocess.run([wasmer, "--version"], capture_output=True, text=True).stdout)
folder = "v1-" + (version.group(1) if version else "unknown")
features = cache / "features" / folder / (sha + ".txt")
text = features.read_text().strip() if features.is_file() else ""
good = len(text) == 13 and set(text) <= {"0", "1"}
if good:
    print("features file found in features/%s: %s.txt, %s" % (folder, sha, text))
else:
    listing = sorted(str(f.relative_to(cache)) for f in cache.rglob("*") if f.is_file() and "compiled" not in f.parts)
    print("no features file in features/%s; files of the cache folder besides compiled/: %s" % (folder, listing[:8] or "none"))
features.unlink(missing_ok=True)
c, cc, rc = start()
print("third start %.0f ms (exit %d, result %s), the features detected again" % (c, cc, rc))
print("MEASURE second_over_third_percent %.1f" % (100 * b / c))
sys.exit(0 if (ca, cb, cc) == (0, 0, 0) and (ra, rb, rc) == ("42", "42", "42") and good else 1)
