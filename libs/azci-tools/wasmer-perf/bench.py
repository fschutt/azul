#!/usr/bin/env python3
"""bench.py <section> [key=value ...]: native against WASM on one machine. Sections: compute, sys, startup.

Environment (set by bench.sh): WP_OUT (folder of the raw files), ENGINE_STORE (the Wasmer of the store), ENGINE_PERF (our build with LLVM and the knobs),
KERNELS_WASM, KERNELS_NATIVE_CLANG, KERNELS_NATIVE_GCC, SYS_WASM, SYS_NATIVE, HELLO_WASM, HELLO_NATIVE, CHILD_WASM, CHILD_NATIVE, WORK (a folder on the
runner's disk), HOMES (a folder for the Wasmer cache folders), ROUNDS, REPS, ENGINES (list), KERNEL_LIST, BUDGET_S (seconds of this section).
Every result is a line "RESULT | <section> | ...". The raw samples go to $WP_OUT/<section>.tsv."""
import json
import os
import re
import statistics
import subprocess
import sys
import threading
import time

E = os.environ
OUT = E.get("WP_OUT", ".")
ROUNDS = int(E.get("ROUNDS", "3"))
REPS = int(E.get("REPS", "4"))
T_START = time.time()
BUDGET = float(E.get("BUDGET_S", "2400"))


def run_ru(argv, env=None, timeout=900):
    """One process: (wall s, user s, system s, peak KB, exit code, stdout, stderr). User time, system time and peak memory are those of exactly this process (wait4)."""
    e = dict(os.environ)
    if env:
        e.update(env)
    t0 = time.time()
    p = subprocess.Popen(argv, env=e, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    bufs = {}
    timer = threading.Timer(timeout, p.kill)
    timer.start()

    def drain(name, f):
        bufs[name] = f.read()
    th = [threading.Thread(target=drain, args=(n, f)) for n, f in (("o", p.stdout), ("e", p.stderr))]
    for t in th:
        t.start()
    try:
        _, status, ru = os.wait4(p.pid, 0)
    except ChildProcessError:
        status, ru = 0, None
    timer.cancel()
    wall = time.time() - t0
    for t in th:
        t.join()
    rc = os.waitstatus_to_exitcode(status)
    return (wall, ru.ru_utime if ru else 0, ru.ru_stime if ru else 0, ru.ru_maxrss if ru else 0, rc,
            bufs.get("o", b"").decode("utf-8", "replace"), bufs.get("e", b"").decode("utf-8", "replace"))


def med(xs):
    return statistics.median(xs) if xs else float("nan")


def spread(xs):
    return (max(xs) - min(xs)) / med(xs) * 100 if xs and med(xs) else 0.0


def engine_argv(name, module, args, extra_wasm=(), after=()):
    """argv and env of one engine. native-*: module is the native program."""
    home = os.path.join(E.get("HOMES", "."), "home-" + name)
    os.makedirs(home, exist_ok=True)
    if name.startswith("native"):
        return [module] + list(args), {}
    store, perf = E["ENGINE_STORE"], E.get("ENGINE_PERF", "")
    env = {"WASMER_DIR": home, "WASMER_CACHE_DIR": os.path.join(home, "cache")}
    comp = {"cranelift": (store, "--cranelift"), "singlepass": (store, "--singlepass"), "llvm": (perf, "--llvm"),
            "llvm-none": (perf, "--llvm"), "llvm-less": (perf, "--llvm"), "llvm-default": (perf, "--llvm"),
            "cranelift-perf": (perf, "--cranelift"), "stock-cranelift": (E.get("ENGINE_STOCK", ""), "--cranelift"),
            "stock-llvm": (E.get("ENGINE_STOCK", ""), "--llvm"), "stock-singlepass": (E.get("ENGINE_STOCK", ""), "--singlepass")}
    if name not in comp or not comp[name][0]:
        return None, None
    binary, flag = comp[name]
    if name in ("llvm-none", "llvm-less", "llvm-default"):
        env["AZCI_LLVM_OPT"] = name.split("-", 1)[1]
    argv = [binary, "run", flag] + list(extra_wasm) + [module] + list(after) + ["--"] + list(args)
    return argv, env


def over_budget():
    return time.time() - T_START > BUDGET


def result(*fields):
    print("RESULT | " + " | ".join(str(f) for f in fields), flush=True)


def compute():
    kernels = E.get("KERNEL_LIST", "").split() or subprocess.run([E["KERNELS_NATIVE_CLANG"]], capture_output=True, text=True).stdout.split()
    engines = E.get("ENGINES", "native-clang native-gcc cranelift singlepass llvm llvm-none llvm-less llvm-default").split()
    mod = {"native-clang": E.get("KERNELS_NATIVE_CLANG"), "native-gcc": E.get("KERNELS_NATIVE_GCC")}
    rows = {}
    raw = open(os.path.join(OUT, "compute.tsv"), "w")
    raw.write("kernel\tengine\tround\trep\tms\tchecksum\twall_s\n")
    for eng in engines:
        if over_budget():
            result("compute", eng, "skipped", "budget")
            continue
        module = mod.get(eng) or E["KERNELS_WASM"]
        if not module or not os.path.exists(module):
            result("compute", eng, "skipped", "no program")
            continue
        argv, env = engine_argv(eng, module, ["fib", "1"])
        if argv is None:
            result("compute", eng, "skipped", "no engine for it")
            continue
        if not eng.startswith("native"):  # the first start compiles the module (discarded; its time is the compile time)
            w, u, s, kb, rc, out, err = run_ru(argv, env, timeout=1800)
            result("compute-cold", eng, "compile and first run of kernels.wasm", "%.2f s wall" % w, "exit %d" % rc, (err or out)[-120:].replace("\n", " ") if rc else "")
            if rc:
                continue
        for k in kernels:
            if over_budget():
                break
            sums, per_round, firsts = set(), [], []
            ok = True
            for rnd in range(ROUNDS):
                argv, env = engine_argv(eng, module, [k, str(REPS)])
                w, u, s, kb, rc, out, err = run_ru(argv, env, timeout=900)
                ms = []
                for line in out.splitlines():
                    m = re.match(r"K (\S+) (\d+) ([0-9.]+) (\S+)", line)
                    if m:
                        ms.append(float(m.group(3)))
                        sums.add(m.group(4))
                        raw.write("%s\t%s\t%d\t%s\t%s\t%s\t%.3f\n" % (k, eng, rnd, m.group(2), m.group(3), m.group(4), w))
                if rc or len(ms) < REPS:
                    ok = False
                    result("compute", k, eng, "FAILED", "exit %d" % rc, (err or out)[-160:].replace("\n", " "))
                    break
                firsts.append(ms[0])
                per_round.append(med(ms[1:]))
            if ok:
                rows[(k, eng)] = (med(per_round), min(per_round), max(per_round), sorted(sums))
                result("compute", k, eng, "median %.1f ms" % med(per_round), "min %.1f" % min(per_round), "max %.1f" % max(per_round), "spread %.1f%%" % spread(per_round),
                       "first rep %.1f" % med(firsts), "checksum %s" % ",".join(sorted(sums)))
        raw.flush()
    raw.close()
    # the table
    print("TABLE | compute: median ms of one repetition (rounds %d, reps %d, first repetition dropped), ratio to native-clang" % (ROUNDS, REPS))
    hdr = [e for e in engines if any((k, e) in rows for k in kernels)]
    print("TABLE | %-14s | " % "kernel" + " | ".join("%-18s" % e for e in hdr))
    for k in kernels:
        base = rows.get((k, "native-clang"), (None,))[0]
        cells = []
        for e in hdr:
            r = rows.get((k, e))
            if not r:
                cells.append("%-18s" % "-")
            else:
                cells.append("%-18s" % ("%.0f (%.2fx)" % (r[0], r[0] / base) if base else "%.0f" % r[0]))
        print("TABLE | %-14s | " % k + " | ".join(cells))
    # checksum agreement
    for k in kernels:
        allsums = set()
        for e in hdr:
            if (k, e) in rows:
                allsums.add(tuple(sorted(set(rows[(k, e)][3]))))
        if len(allsums) > 1:
            result("compute", k, "CHECKSUM DIFFERS", sorted(allsums))
    json.dump({"%s|%s" % key: val[:3] for key, val in rows.items()}, open(os.path.join(OUT, "compute.json"), "w"))


def sysbench():
    engines = E.get("SYS_ENGINES", "native cranelift singlepass llvm").split()
    work = E["WORK"]
    os.makedirs(work, exist_ok=True)
    rows = {}
    raw = open(os.path.join(OUT, "sys.tsv"), "w")
    raw.write("test\tengine\tround\tops\tms\tns_per_op\tnote\n")
    for eng in engines:
        if over_budget():
            result("sys", eng, "skipped", "budget")
            continue
        cases = E.get("SYS_CASES", "all").split()  # SYS_CASES="readdir10k readdir10k_stat" runs only these tests of sys.c, one process each
        runs = []
        for case in cases:
            if eng.startswith("native"):
                argv, env = [E["SYS_NATIVE"], case], {"WORKDIR": work, "CHILD": E["CHILD_NATIVE"]}
            else:
                argv, env = engine_argv(eng, E["SYS_WASM"], [case], extra_wasm=["--volume", work + ":/work", "--env", "WORKDIR=/work", "--env", "CHILD=/work/child.wasm"])
                if argv is None:
                    result("sys", eng, "skipped", "no engine for it")
                    break
            runs.append((argv, env))
        if not runs:
            continue
        samples = {}
        for rnd in range(ROUNDS):
          for argv, env in runs:
            w, u, s, kb, rc, out, err = run_ru(argv, env, timeout=1200)
            if rc:
                result("sys", eng, "round %d" % rnd, "exit %d" % rc, (err or out)[-200:].replace("\n", " "))
            for line in out.splitlines():
                m = re.match(r"S (\S+) (\d+) ([0-9.]+) ([0-9.]+) ?(.*)", line)
                if m:
                    samples.setdefault(m.group(1), []).append((float(m.group(4)), float(m.group(3)), int(m.group(2)), m.group(5)))
                    raw.write("%s\t%s\t%d\t%s\t%s\t%s\t%s\n" % (m.group(1), eng, rnd, m.group(2), m.group(3), m.group(4), m.group(5)))
        for t, v in samples.items():
            rows[(t, eng)] = (med([x[0] for x in v]), spread([x[0] for x in v]), v[0][3], v[0][2])
        raw.flush()
    raw.close()
    tests = []
    for (t, e) in rows:
        if t not in tests:
            tests.append(t)
    hdr = [e for e in engines if any((t, e) in rows for t in tests)]
    print("TABLE | sys: ns per operation (median of %d rounds), ratio to native" % ROUNDS)
    print("TABLE | %-24s | " % "test" + " | ".join("%-20s" % e for e in hdr) + " | note")
    for t in tests:
        base = rows.get((t, "native"), (None,))[0]
        cells = []
        for e in hdr:
            r = rows.get((t, e))
            cells.append("%-20s" % ("-" if not r else ("%.0f (%.1fx)" % (r[0], r[0] / base) if base else "%.0f" % r[0])))
        note = next((rows[(t, e)][2] for e in hdr if (t, e) in rows and rows[(t, e)][2]), "")
        print("TABLE | %-24s | " % t + " | ".join(cells) + " | " + note)
    for (t, e), r in sorted(rows.items()):
        result("sys", t, e, "%.1f ns/op" % r[0], "spread %.1f%%" % r[1], r[2])
    json.dump({"%s|%s" % key: val[:2] for key, val in rows.items()}, open(os.path.join(OUT, "sys.json"), "w"))


def startup():
    work = E["WORK"]
    N = int(E.get("START_N", "15"))
    store, perf = E["ENGINE_STORE"], E.get("ENGINE_PERF", "")
    # 1. the process alone
    for name, b in (("store engine", store), ("perf engine", perf), ("stock 7.6.0", E.get("ENGINE_STOCK", ""))):
        if not b:
            continue
        ws = []
        for _ in range(N):
            w, u, s, kb, rc, out, err = run_ru([b, "--version"])
            ws.append((w, u + s, kb))
        result("startup", "%s --version" % name, "median %.1f ms" % (med([x[0] for x in ws]) * 1e3), "cpu %.1f ms" % (med([x[1] for x in ws]) * 1e3), "peak %d MB" % (med([x[2] for x in ws]) / 1024), "min %.1f ms" % (min(x[0] for x in ws) * 1e3))
    # 2. hello: native, then each compiler cold and warm
    ws = []
    for _ in range(N):
        w, u, s, kb, rc, out, err = run_ru([E["HELLO_NATIVE"]])
        ws.append(w)
    result("startup", "native hello", "median %.2f ms" % (med(ws) * 1e3), "min %.2f ms" % (min(ws) * 1e3))
    ws = []
    for _ in range(N):
        w, u, s, kb, rc, out, err = run_ru([E["HELLO_NATIVE"], "quiet"])
        ws.append(w)
    for eng in E.get("START_ENGINES", "cranelift singlepass llvm stock-cranelift").split():
        argv, env = engine_argv(eng, E["HELLO_WASM"], [])
        if argv is None:
            continue
        colds = []
        for i in range(3):
            env_i = dict(env)
            env_i["WASMER_DIR"] = os.path.join(E.get("HOMES", "."), "cold-%s-%d" % (eng, i))
            env_i["WASMER_CACHE_DIR"] = os.path.join(env_i["WASMER_DIR"], "cache")
            w, u, s, kb, rc, out, err = run_ru(argv, env_i, timeout=600)
            colds.append(w)
            if rc:
                result("startup", eng, "hello cold", "exit %d" % rc, (err or out)[-160:].replace("\n", " "))
        warm = []
        w, u, s, kb, rc, out, err = run_ru(argv, env)  # fills the cache
        for _ in range(N):
            w, u, s, kb, rc, out, err = run_ru(argv, env)
            warm.append((w, u + s, kb))
        result("startup", eng, "hello cold (compile) median %.0f ms" % (med(colds) * 1e3), "warm median %.1f ms" % (med([x[0] for x in warm]) * 1e3), "min %.1f ms" % (min(x[0] for x in warm) * 1e3),
               "cpu %.1f ms" % (med([x[1] for x in warm]) * 1e3), "peak %d MB" % (med([x[2] for x in warm]) / 1024), "spread %.0f%%" % spread([x[0] for x in warm]))
    # 3. a module of the store: python and its start
    py = E.get("PYTHON_WEBC")
    if py and os.path.exists(py):
        for eng in ("cranelift", "llvm"):
            argv, env = engine_argv(eng, py, ["--version"], after=["--entrypoint", "python"])
            if argv is None:
                continue
            w0, u, s, kb, rc, out, err = run_ru(argv, env, timeout=1800)
            warm = [run_ru(argv, env)[0] for _ in range(5)]
            result("startup", eng, "python.webc --version", "first %.1f s" % w0, "warm median %.0f ms" % (med(warm) * 1e3), "exit %d" % rc, (out + err)[:60].replace("\n", " "))


if __name__ == "__main__":
    sec = sys.argv[1]
    {"compute": compute, "sys": sysbench, "startup": startup}[sec]()
