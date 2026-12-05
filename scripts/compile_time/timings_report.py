#!/usr/bin/env python3
"""Read a `cargo build --timings` HTML report and print where the wall time went.

    python3 scripts/compile_time/timings_report.py cargo-timing.html [--top 30] [--ncpu 4]
        [--rustc rustc.tsv] [--link link.tsv]

The report is cargo's own HTML. Its UNIT_DATA table holds one entry per unit: when it started, how long it ran,
when its metadata was ready, and which units it unlocked. From that the script prints:

  * the wall time and the CPU use over time,
  * the units that ran longest,
  * the critical path: the chain of units, each one started by the one before it, that ends last,
  * the time spent with one, two and all cores busy.

--rustc is the log of scripts/compile_time/rustc_wrap.sh (wall, user, system seconds and peak memory of each
rustc call). --link is the log of scripts/compile_time/link_wrap.sh.
"""
import argparse
import collections
import json
import re
import sys


def load(path):
    text = open(path, encoding="utf-8", errors="replace").read()
    out = {}
    for name in ("UNIT_DATA", "CONCURRENCY_DATA", "CPU_USAGE"):
        m = re.search(r"const %s = (\[.*?\n\]);" % name, text, re.S)
        out[name] = json.loads(m.group(1)) if m else []
    return out


def label(u):
    target = (u.get("target") or "").strip()
    mode = u.get("mode") or ""
    if mode == "run-custom-build":
        return "%s %s (run build script)" % (u["name"], u["version"])
    if "build-script" in target or target.startswith("custom-build"):
        return "%s %s (compile build script)" % (u["name"], u["version"])
    extra = (" " + target) if target else ""
    return "%s %s%s" % (u["name"], u["version"], extra)


def critical_path(units):
    """Walk back from the unit that ends last: its starter is the unit whose output let it start, latest first."""
    end = lambda u: u["start"] + u["duration"]
    # (time the dependency was ready, unit index) per unit
    ready = collections.defaultdict(list)
    for u in units:
        for i in u.get("unlocked_units") or []:
            ready[i].append((end(u), u["i"]))
        rm = u.get("rmeta_time")
        for i in u.get("unlocked_rmeta_units") or []:
            ready[i].append((u["start"] + (rm if rm is not None else u["duration"]), u["i"]))
    by_i = {u["i"]: u for u in units}
    cur = max(units, key=end)
    chain = []
    seen = set()
    while cur is not None and cur["i"] not in seen:
        seen.add(cur["i"])
        starter = max(ready[cur["i"]]) if ready.get(cur["i"]) else None
        wait = cur["start"] - starter[0] if starter else cur["start"]
        chain.append((cur, wait))
        cur = by_i.get(starter[1]) if starter else None
    chain.reverse()
    return chain


def busy_profile(conc, ncpu):
    """Seconds with k units running, from the CONCURRENCY_DATA samples (t, active)."""
    hist = collections.Counter()
    for a, b in zip(conc, conc[1:]):
        hist[min(a["active"], ncpu)] += b["t"] - a["t"]
    return hist


def read_tsv(path, ncols):
    rows = []
    try:
        for line in open(path, encoding="utf-8", errors="replace"):
            p = line.rstrip("\n").split("\t")
            if len(p) >= ncols:
                rows.append(p)
    except OSError:
        pass
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("html")
    ap.add_argument("--top", type=int, default=30)
    ap.add_argument("--ncpu", type=int, default=4)
    ap.add_argument("--rustc")
    ap.add_argument("--link")
    a = ap.parse_args()

    d = load(a.html)
    units = d["UNIT_DATA"]
    if not units:
        sys.exit("no UNIT_DATA in the report")
    wall = max(u["start"] + u["duration"] for u in units)
    cpu_s = sum(u["duration"] for u in units)
    print("units: %d   wall: %.1f s (%.1f min)   sum of unit times: %.1f s   mean units running: %.2f"
          % (len(units), wall, wall / 60, cpu_s, cpu_s / wall))
    cpu = d["CPU_USAGE"]
    if len(cpu) > 1:
        tot = sum((b[0] - a_[0]) * a_[1] for a_, b in zip(cpu, cpu[1:])) / (cpu[-1][0] - cpu[0][0])
        print("mean CPU use over the build: %.1f %% of the machine" % tot)
    hist = busy_profile(d["CONCURRENCY_DATA"], a.ncpu)
    if hist:
        print("\ntime with k units running (k capped at %d):" % a.ncpu)
        for k in sorted(hist):
            print("  %d: %7.1f s  %4.1f %%" % (k, hist[k], 100 * hist[k] / wall))

    print("\nlongest units:")
    print("  %8s %8s %8s  %s" % ("start", "secs", "rmeta", "unit"))
    for u in sorted(units, key=lambda u: -u["duration"])[: a.top]:
        rm = u.get("rmeta_time")
        print("  %8.1f %8.1f %8s  %s" % (u["start"], u["duration"], "%.1f" % rm if rm is not None else "-", label(u)))

    chain = critical_path(units)
    print("\ncritical path (%d units; each started by the one above it):" % len(chain))
    print("  %8s %8s %8s  %s" % ("start", "secs", "waited", "unit"))
    on_path = 0.0
    for u, wait in chain:
        on_path += u["duration"]
        print("  %8.1f %8.1f %8.1f  %s" % (u["start"], u["duration"], wait, label(u)))
    print("  the chain runs %.1f s of the %.1f s wall (%.0f %%)" % (on_path, wall, 100 * on_path / wall))

    # the time after the last third-party unit finished: what only the workspace crates hold up
    ws = [u for u in units if label(u).startswith(("azul", "webrender", "wr_", "glyph_rasterizer", "peek-poke", "swgl", "dll"))]
    if ws:
        print("\nworkspace-side units: %d, first start %.1f s" % (len(ws), min(u["start"] for u in ws)))

    rows = read_tsv(a.rustc, 8) if a.rustc else []
    if rows:
        agg = collections.defaultdict(lambda: [0.0, 0.0, 0.0, 0, 0])
        for name, ty, wall_s, user, sys_, rss, cgu, opt in [r[:8] for r in rows]:
            try:
                w, us, sy, m = float(wall_s), float(user), float(sys_), int(rss)
            except ValueError:
                continue
            x = agg[(name, ty)]
            x[0] += w; x[1] += us; x[2] += sy; x[3] = max(x[3], m); x[4] += 1
        print("\nrustc calls by wall time (wall s, user+sys s, peak RSS MiB):")
        for (name, ty), x in sorted(agg.items(), key=lambda kv: -kv[1][0])[: a.top]:
            print("  %8.1f %8.1f %8.0f  %s [%s]%s" % (x[0], x[1] + x[2], x[3] / 1024, name, ty, " x%d" % x[4] if x[4] > 1 else ""))
        big = max(agg.items(), key=lambda kv: kv[1][3])
        print("peak memory of one rustc: %.0f MiB (%s)" % (big[1][3] / 1024, big[0][0]))
        tot_user = sum(x[1] + x[2] for x in agg.values())
        print("CPU seconds in rustc (user+sys): %.0f" % tot_user)

    links = read_tsv(a.link, 2) if a.link else []
    if links:
        print("\nlinks (seconds):")
        tot = 0.0
        for name, secs in sorted(links, key=lambda r: -float(r[1]))[:12]:
            print("  %8.2f  %s" % (float(secs), name))
        for _, secs in links:
            tot += float(secs)
        print("  %d links, %.1f s together" % (len(links), tot))


if __name__ == "__main__":
    main()
