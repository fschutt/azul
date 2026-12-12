"""smaps-run.py <out.json> <argv1.json> [<argv2.json> ...]: runs the commands at the same time (each file: a JSON list of arguments),
samples /proc/<pid>/smaps of each every 0.5 s, and prints the memory at the moment of the highest total: by kind of mapping,
the largest mappings, and the sum of PSS and RSS over the processes. Reads only the numbers of the mappings."""
import json, os, subprocess, sys, time

out = sys.argv[1]
procs = [subprocess.Popen(json.load(open(f)), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=dict(os.environ, RUST_BACKTRACE="0")) for f in sys.argv[2:]]

def read(pid):
    maps = []
    cur = None
    try:
        for l in open("/proc/%d/smaps" % pid):
            p = l.split()
            if len(p) >= 5 and "-" in p[0] and not l.startswith(("Rss", "Pss", "Size")) and p[0][0] in "0123456789abcdef" and ":" not in p[0]:
                a, b = [int(x, 16) for x in p[0].split("-")]
                cur = {"start": a, "size_kb": (b - a) // 1024, "perms": p[1], "name": p[5] if len(p) > 5 else "", "rss": 0, "pss": 0, "anon": 0}
                maps.append(cur)
            elif cur is not None and l.startswith("Rss:"): cur["rss"] = int(p[1])
            elif cur is not None and l.startswith("Pss:"): cur["pss"] = int(p[1])
            elif cur is not None and l.startswith("Anonymous:"): cur["anon"] = int(p[1])
    except Exception:
        return None
    return maps

def kind(m):
    n, perms = m["name"], m["perms"]
    if n and ("/cache/" in n or n.endswith(".wasmu") or ".wasm" in n):
        return "file: engine cache or wasm file"
    if n and not n.startswith("["):
        return "file: program and libraries"
    if n == "[heap]" or n == "[stack]":
        return n
    if "x" in perms:
        return "anonymous executable (code)"
    if m["size_kb"] >= 128 * 1024 and "w" in perms:
        return "anonymous rw, 128 MB or larger (linear memory)"
    if "w" in perms:
        return "anonymous rw, smaller"
    return "anonymous, no access or read only"

best, timeline = None, []
t0 = time.time()
while any(p.poll() is None for p in procs):
    allm = []
    for p in procs:
        if p.poll() is None:
            m = read(p.pid)
            if m: allm.append(m)
    tot_rss = sum(x["rss"] for m in allm for x in m); tot_pss = sum(x["pss"] for m in allm for x in m)
    timeline.append((round(time.time() - t0, 1), tot_rss // 1024, tot_pss // 1024))
    if best is None or tot_rss > best[0]:
        best = (tot_rss, tot_pss, allm, round(time.time() - t0, 1))
    time.sleep(0.5)
rcs = [p.returncode for p in procs]
if not best:
    print("RESULT | memory | no sample"); sys.exit()
tot_rss, tot_pss, allm, tt = best
agg = {}
for m in allm:
    for x in m:
        a = agg.setdefault(kind(x), {"rss": 0, "pss": 0, "anon": 0, "n": 0}); a["rss"] += x["rss"]; a["pss"] += x["pss"]; a["anon"] += x["anon"]; a["n"] += 1
print("RESULT | memory | %d process(es), exits %s | peak at %.1f s: sum RSS %d MB, sum PSS %d MB" % (len(procs), rcs, tt, tot_rss // 1024, tot_pss // 1024))
for k, a in sorted(agg.items(), key=lambda kv: -kv[1]["rss"]):
    if a["rss"] >= 1024:
        print("    %-52s %5d mappings, RSS %6d MB, PSS %6d MB, anonymous %6d MB" % (k, a["n"], a["rss"] // 1024, a["pss"] // 1024, a["anon"] // 1024))
big = sorted((x for m in allm[:1] for x in m), key=lambda x: -x["rss"])[:8]
for x in big:
    print("    first process, mapping %x: size %6d MB, RSS %6d MB, PSS %6d MB, %s %s" % (x["start"], x["size_kb"] // 1024, x["rss"] // 1024, x["pss"] // 1024, x["perms"], x["name"][-60:]))
print("    RSS over time (s:MB, every 2 s): " + " ".join("%s:%d" % (t, r) for t, r, _ in timeline[::4])[:600])
json.dump({"timeline": timeline, "agg": agg}, open(out, "w"))
