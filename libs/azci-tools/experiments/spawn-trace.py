"""spawn-trace.py <trace file> <label>

Reads the lines of AZCI_SPAWN_TRACE (see wasmer-local-patches.py) and prints one RESULT line for each step of the spawn of a process, in milliseconds.
Steps (all times are wall clock microseconds taken by the engine itself):
  fork       the system call proc_spawn3 starts, until the environment of the child is forked
  prepare    arguments, descriptors and signals of the child
  find       the binary factory looks for the file: the search of PATH, the open and the read of the file (see READ and LOADEXE lines)
  hash       sha256 of the whole file (with the page faults of a mapped file)
  load       the module cache answers (memory hit, or the folder: map the artifact and copy the code)
  exec       the task of the child is created
  instantiate  from the call of the task to the first line of run_exec (the store, the imports, the instance)
  bootstrap  run_exec until the call of the start function is prepared
  to main    the system call starts, until the first line of the child (all of the above)
"""
import collections, statistics, sys

path, label = sys.argv[1], sys.argv[2]
ev = collections.defaultdict(list)
for line in open(path, errors="replace"):
    p = line.split()
    if not p:
        continue
    d = {}
    for tok in p[1:]:
        k, _, v = tok.partition("=")
        d[k] = int(v) if v.lstrip("-").isdigit() else v
    ev[p[0]].append(d)

def stats(name, xs, unit=1000.0):
    if not xs:
        return
    xs = sorted(x / unit for x in xs)
    p90 = xs[min(len(xs) - 1, int(len(xs) * 0.9))]
    print("RESULT | spawn trace | %s | %-22s | n %4d | sum %9.1f ms | median %8.2f ms | p90 %8.2f | max %8.2f" % (label, name, len(xs), sum(xs), statistics.median(xs), p90, xs[-1]))

spawn = ev.get("SPAWN", [])
ps3 = {d["pid"]: d for d in ev.get("PS3", [])}
run = {d["pid"]: d["t"] for d in ev.get("RUN", [])}
boot = {d["pid"]: d["t"] for d in ev.get("BOOT", [])}
main = {d["pid"]: d["t"] for d in ev.get("MAIN", [])}
print("RESULT | spawn trace | %s | spawns %d (kind: %s), names: %s" % (
    label, len(spawn), ", ".join("%s %d" % kv for kv in collections.Counter(d["kind"] for d in spawn).items()),
    ", ".join("%s %d" % (k.rsplit("/", 1)[-1], v) for k, v in collections.Counter(d["name"] for d in spawn).most_common(6))))
for sel, title in ((lambda d: d["name"].endswith("rustc.wasm") or d["name"].endswith("/rustc"), "rustc"), (lambda d: True, "all")):
    rows = [d for d in spawn if sel(d)]
    if not rows:
        continue
    pre = "%s: " % title
    stats(pre + "fork", [ps3[d["pid"]]["t1"] - ps3[d["pid"]]["t0"] for d in rows if d["pid"] in ps3])
    stats(pre + "prepare", [ps3[d["pid"]]["t2"] - ps3[d["pid"]]["t1"] for d in rows if d["pid"] in ps3])
    stats(pre + "find", [d["found"] - d["begin"] for d in rows])
    stats(pre + "hash", [d["hashed"] - d["found"] for d in rows])
    stats(pre + "load", [d["loaded"] - d["hashed"] for d in rows])
    stats(pre + "exec", [d["execd"] - d["loaded"] for d in rows])
    stats(pre + "spawn() total", [d["execd"] - d["begin"] for d in rows])
    stats(pre + "instantiate", [run[d["pid"]] - d["loaded"] for d in rows if d["pid"] in run])
    stats(pre + "bootstrap", [boot[d["pid"]] - run[d["pid"]] for d in rows if d["pid"] in boot and d["pid"] in run])
    stats(pre + "start call", [main[d["pid"]] - boot[d["pid"]] for d in rows if d["pid"] in main and d["pid"] in boot])
    stats(pre + "to main", [main[d["pid"]] - ps3[d["pid"]]["t0"] for d in rows if d["pid"] in main and d["pid"] in ps3])
reads = ev.get("READ", [])
if reads:
    big = [d for d in reads if d["size"] > 1000000]
    print("RESULT | spawn trace | %s | file reads %d (over 1 MB: %d, handed over as one buffer: %d, read into memory: %d)" % (
        label, len(reads), len(big), sum(1 for d in big if d["owned"] == 1), sum(1 for d in big if d["owned"] == 0)))
    stats("read: open", [d["open_us"] for d in big])
    stats("read: read", [d["read_us"] for d in big])
    sizes = collections.Counter(d["size"] for d in big)
    print("RESULT | spawn trace | %s | sizes of the files read (over 1 MB): %s" % (
        label, ", ".join("%d bytes (%.1f MB) x%d" % (k, k / 1048576.0, v) for k, v in sizes.most_common(4))))
    rates = sorted(d["size"] / d["read_us"] / 1000.0 for d in big if d["read_us"] > 0)
    if rates:
        print("RESULT | spawn trace | %s | read rate of those files: median %.2f GB/s" % (label, statistics.median(rates)))
    hrates = sorted(d["size"] / (d["hashed"] - d["found"]) / 1000.0 for d in spawn if d.get("kind") == "wasm" and d.get("size", 0) > 1000000 and d["hashed"] > d["found"])
    if hrates:
        print("RESULT | spawn trace | %s | sha256 rate over those files: median %.2f GB/s" % (label, statistics.median(hrates)))
lx = ev.get("LOADEXE", [])
if lx:
    stats("loadexe ok", [d["us"] for d in lx if d["ok"] == "true"])
    stats("loadexe not found", [d["us"] for d in lx if d["ok"] != "true"])
cache = ev.get("CACHE", [])
if cache:
    hit = [d for d in cache if str(d["primary"]).startswith("hit")]
    miss = [d for d in cache if d["primary"] == "miss"]
    waited = [d for d in cache if d["primary"] == "hit-after-wait"]
    print("RESULT | spawn trace | %s | module cache lookups %d: memory hits %d (after waiting for a load: %d), loads from the folder %d (answered: %d)" % (
        label, len(cache), len(hit), len(waited), len(miss), sum(1 for d in miss if d["fallback"] == "true")))
    stats("cache: memory hit", [d["t1"] - d["t0"] for d in hit])
    stats("cache: folder load", [d["t2"] - d["t1"] for d in miss])
    stats("cache: wait for the lock", [d["t1"] - d["t0"] for d in miss])
    pts = sorted([(d["t1"], 1) for d in miss] + [(d["t2"], -1) for d in miss])
    cur = peak = 0
    for _, s in pts:
        cur += s; peak = max(peak, cur)
    keys = collections.Counter(d["key"] for d in miss)
    print("RESULT | spawn trace | %s | folder loads at the same time at most %d; per module: %s" % (label, peak, ", ".join("%s x%d" % kv for kv in keys.most_common(6))))
