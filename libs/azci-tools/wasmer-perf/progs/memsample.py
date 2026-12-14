#!/usr/bin/env python3
"""memsample.py <label> <interval seconds> <pid> [<pid> ...]

Samples /proc/<pid>/smaps_rollup of every pid until all of them are gone (or a zombie) and prints RESULT lines:
  the peak of the sum of Rss, the peak of the sum of Pss, the largest Rss of one process, the peak drop of MemAvailable of the system,
  and, for the sample with the largest sum of Rss, the mappings that hold most of it (kind: anonymous, the file of a mapping, stack, heap)
  with the Rss, Pss, Private and Shared parts of each.
Pss splits a page that n processes map by n: the sum of the Pss over the processes is what the node really spends. Private_Dirty and Anonymous are not shared.
Everything printed is measured on this machine at the time; nothing is modelled."""
import os
import sys
import time


def meminfo():
    out = {}
    with open("/proc/meminfo") as f:
        for line in f:
            k, _, v = line.partition(":")
            out[k] = int(v.split()[0])
    return out


def alive(pid):
    try:
        with open("/proc/%d/stat" % pid) as f:
            return f.read().rsplit(")", 1)[1].split()[0] not in ("Z", "X")
    except OSError:
        return False


def rollup(pid):
    d = {}
    try:
        with open("/proc/%d/smaps_rollup" % pid) as f:
            for line in f:
                p = line.split()
                if len(p) >= 2 and p[0].endswith(":") and p[1].isdigit():
                    d[p[0][:-1]] = int(p[1])
    except OSError:
        pass
    return d


def mappings(pid):
    rows = []
    cur = None
    try:
        with open("/proc/%d/smaps" % pid) as f:
            for line in f:
                p = line.split()
                if not p:
                    continue
                if "-" in p[0] and not p[0].endswith(":") and len(p) >= 5:
                    name = p[5] if len(p) > 5 else "[anonymous]"
                    cur = {"range": p[0], "perms": p[1], "name": name}
                    rows.append(cur)
                elif cur is not None and p[0].endswith(":") and len(p) >= 2 and p[1].isdigit():
                    cur[p[0][:-1]] = int(p[1])
    except OSError:
        pass
    return rows


def main():
    label, interval = sys.argv[1], float(sys.argv[2])
    pids = [int(x) for x in sys.argv[3:]]
    base = meminfo()["MemAvailable"]
    peak_rss = peak_pss = peak_one = 0
    min_avail = base
    best = None
    samples = 0
    peak_priv = peak_anon = 0
    while any(alive(p) for p in pids):
        roll = {p: rollup(p) for p in pids if alive(p)}
        rss = sum(r.get("Rss", 0) for r in roll.values())
        pss = sum(r.get("Pss", 0) for r in roll.values())
        priv = sum(r.get("Private_Clean", 0) + r.get("Private_Dirty", 0) for r in roll.values())
        anon = sum(r.get("Anonymous", 0) for r in roll.values())
        peak_pss = max(peak_pss, pss)
        peak_priv = max(peak_priv, priv)
        peak_anon = max(peak_anon, anon)
        if roll:
            peak_one = max(peak_one, max(r.get("Rss", 0) for r in roll.values()))
        min_avail = min(min_avail, meminfo()["MemAvailable"])
        if rss > peak_rss:
            peak_rss = rss
            best = (dict(roll), {p: mappings(p) for p in roll})
        samples += 1
        time.sleep(interval)
    mb = lambda kb: "%d MB" % (kb // 1024)
    n = len(pids)
    print("RESULT | mem | %s | %d processes, %d samples | peak sum of Rss %s | peak sum of Pss %s | peak sum of private pages %s | peak sum of anonymous %s | largest Rss of one process %s | peak drop of MemAvailable %s" % (
        label, n, samples, mb(peak_rss), mb(peak_pss), mb(peak_priv), mb(peak_anon), mb(peak_one), mb(base - min_avail)))
    if best:
        roll, maps = best
        agg = {}
        for p, rows in maps.items():
            for m in rows:
                name = m["name"]
                if name.startswith("/") and name.endswith(".bin"):
                    name = "cache file " + os.path.basename(name)[:12] + "..."
                elif name.startswith("/memfd") or name.startswith("/dev/shm"):
                    name = "shared memory " + name
                elif "[anonymous]" in name or name == "":
                    name = "anonymous"
                a = agg.setdefault(name, {"Rss": 0, "Pss": 0, "Private": 0, "Shared": 0, "Size": 0, "n": 0})
                a["Rss"] += m.get("Rss", 0)
                a["Pss"] += m.get("Pss", 0)
                a["Private"] += m.get("Private_Clean", 0) + m.get("Private_Dirty", 0)
                a["Shared"] += m.get("Shared_Clean", 0) + m.get("Shared_Dirty", 0)
                a["Size"] += m.get("Size", 0)
                a["n"] += 1
        top = sorted(agg.items(), key=lambda kv: -kv[1]["Rss"])[:8]
        for name, a in top:
            print("RESULT | mem | %s | at the sample of the largest Rss | %s | %d mappings | virtual %s | Rss %s | Pss %s | private %s | shared %s" % (
                label, name, a["n"], mb(a["Size"]), mb(a["Rss"]), mb(a["Pss"]), mb(a["Private"]), mb(a["Shared"])))
        # the largest anonymous mappings of the first process: the code copy and the guest memories
        first = sorted(maps)[0] if maps else None
        if first:
            big = sorted((m for m in maps[first] if m["name"] == "[anonymous]" or m["name"] == ""), key=lambda m: -m.get("Rss", 0))[:6]
            for m in big:
                print("RESULT | mem | %s | first process, largest anonymous mappings | %s %s | virtual %s | Rss %s | Pss %s" % (
                    label, m["range"], m["perms"], mb(m.get("Size", 0)), mb(m.get("Rss", 0)), mb(m.get("Pss", 0))))


if __name__ == "__main__":
    main()
