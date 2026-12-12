#!/usr/bin/env python3
"""engine-bench.py: the measurements of suite `engine`. Started by engine-bench.sh, which sets the environment.

Writes ENGINE_OUT/engine-<arch>-<run id>.json (all numbers, machine, run id) and .md (a short table).
Every section catches its own errors: a failed measurement is recorded with its error text and the run goes on.
"""
import json, os, pathlib, platform, re, shutil, signal, statistics, subprocess, sys, threading, time

W = os.environ["WASMER"]
T = pathlib.Path(os.environ["ENGINE_T"])
C = pathlib.Path(os.environ["ENGINE_C"])
OUT = pathlib.Path(os.environ["ENGINE_OUT"])
SECTIONS = os.environ.get("SECTIONS", "").split()
RUN_ID = os.environ.get("GITHUB_RUN_ID", "local")
ARCH = platform.machine()
ENGINES = [e for e in os.environ.get("ENGINES", "cranelift singlepass").split()]
WD = T / "wd"
NCPU = os.cpu_count() or 1
R = {"run_id": RUN_ID, "sections": {}, "notes": []}
HAVE_TIME = os.path.exists("/usr/bin/time")


def mod(name, eng, noeh=False):
    """The module for an engine: Singlepass has no exception handling, so it gets the build without.
    noeh=True gives that build to every engine: fork() and the journal's deep sleep (asyncify) only exist in it."""
    f = C / (f"{name}-noeh.wasm" if (eng == "singlepass" or noeh) else f"{name}.wasm")
    return f if f.exists() else C / f"{name}.wasm"


def usable(eng, module):
    """Does the engine accept the module at all? Returns (ok, error text)."""
    r = run(wcmd(eng, module), env={"WASMER_DIR": str(freshdir(f"usable-{eng}"))}, timeout=120)
    if r["rc"] != 0 and ("does not support" in r["out"] or "Unable to compile" in r["out"] or "error:" in r["out"][:30]):
        return False, cap(r["out"], 160)
    return True, ""


def cap(s, n=300):
    return " ".join(str(s).split())[:n]


def meminfo():
    d = {}
    for line in open("/proc/meminfo"):
        k, v = line.split(":", 1)
        d[k] = int(v.split()[0])
    return d


def machine():
    cpu = ""
    for line in open("/proc/cpuinfo"):
        if line.startswith(("model name", "Model name")) or (not cpu and line.startswith("CPU part")):
            cpu = line.split(":", 1)[1].strip()
            break
    flags = ""
    for line in open("/proc/cpuinfo"):
        if line.startswith(("flags", "Features")):
            flags = " ".join(w for w in line.split(":", 1)[1].split() if w in ("avx2", "avx512f", "sve", "asimd", "neon", "amx_tile"))
            break
    wv = subprocess.run([W, "--version"], capture_output=True, text=True).stdout.strip()
    return {
        "arch": ARCH, "cpu": cpu, "cpu_features": flags, "cores": NCPU, "mem_total_mb": meminfo()["MemTotal"] // 1024,
        "kernel": platform.release(), "runner_name": os.environ.get("RUNNER_NAME", ""), "image": os.environ.get("ImageVersion", ""),
        "wasmer": wv, "wasmer_kind": os.environ.get("WASMER_KIND", ""), "date": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "commit": os.environ.get("GITHUB_SHA", ""),
    }


def wcmd(engine, module, args=(), flags=(), entry=None):
    c = [W, "run"]
    if engine:
        c.append(f"--{engine}")
    c += list(flags)
    if entry:
        c += ["--entrypoint", entry]
    c += [str(module), "--"] + [str(a) for a in args]
    return c


def run(cmd, env=None, timeout=900, cwd=None, sample=False):
    """One command with the numbers of the telemetry record (docs: ci-mesh-flow 10.4): wall_s, cpu_user_s, cpu_sys_s,
    rss_peak_mb, page_faults, bytes_read and bytes_written (512-byte blocks of the kernel, page cache hits not counted),
    threads_peak (sampled every 50 ms when sample=True). Output is the last 4000 characters."""
    e = dict(os.environ)
    e.update(env or {})
    t0 = time.perf_counter()
    p = subprocess.Popen(cmd, env=e, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)
    timer = threading.Timer(timeout, lambda: killgroup_nowait(p))
    timer.start()
    stop = threading.Event()
    state = {"threads": 0}

    def poll():
        while not stop.wait(0.05):
            n = nthreads(p.pid)
            if n and n > state["threads"]:
                state["threads"] = n
    th = None
    if sample:
        th = threading.Thread(target=poll, daemon=True)
        th.start()
    try:
        out = p.stdout.read()
    except Exception:  # noqa: BLE001
        out = b""
    _, status, ru = os.wait4(p.pid, 0)
    p.returncode = os.waitstatus_to_exitcode(status)
    stop.set()
    timer.cancel()
    wall = time.perf_counter() - t0
    rc = p.returncode
    text = out.decode("utf-8", "replace")
    if rc == -9 and wall >= timeout - 1:
        text = "TIMEOUT " + text[-200:]
    res = {"wall": wall, "wall_s": round(wall, 3), "rc": rc, "out": text[-4000:], "user": ru.ru_utime, "sys": ru.ru_stime, "cpu_user_s": round(ru.ru_utime, 3),
           "cpu_sys_s": round(ru.ru_stime, 3), "maxrss_mb": ru.ru_maxrss / 1024, "rss_peak_mb": round(ru.ru_maxrss / 1024, 1), "page_faults": ru.ru_minflt + ru.ru_majflt,
           "bytes_read": ru.ru_inblock * 512, "bytes_written": ru.ru_oublock * 512}
    if sample:
        res["threads_peak"] = state["threads"]
    return res


def killgroup_nowait(p):
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except OSError:
        pass


def files_opened(cmd, env=None):
    """Successful open calls of the whole process tree (strace), for one run; None without strace."""
    if not shutil.which("strace"):
        return None
    f = T / "strace.out"
    e = dict(os.environ)
    e.update(env or {})
    subprocess.run(["strace", "-f", "-qq", "-e", "trace=openat,open,creat", "-o", str(f), *cmd], env=e, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=600)
    n = 0
    try:
        for line in open(f, errors="replace"):
            if " = -1 " not in line and ("openat(" in line or "open(" in line or "creat(" in line):
                n += 1
    except OSError:
        return None
    f.rename(str(f) + f".{int(time.time() * 1000)}")
    return n


def pct(v, p):
    v = sorted(v)
    if not v:
        return None
    k = (len(v) - 1) * p / 100
    f = int(k)
    c = min(f + 1, len(v) - 1)
    return v[f] + (v[c] - v[f]) * (k - f)


def stats(v):
    if not v:
        return {}
    return {"n": len(v), "min": min(v), "p50": pct(v, 50), "p99": pct(v, 99), "max": max(v), "mean": statistics.fmean(v)}


def freshdir(name):
    d = WD / name
    d.mkdir(parents=True, exist_ok=True)
    return d


def dirsize(d):
    n = 0
    for root, _, files in os.walk(d):
        for f in files:
            try:
                n += os.path.getsize(os.path.join(root, f))
            except OSError:
                pass
    return n


def smaps(pid):
    try:
        txt = open(f"/proc/{pid}/smaps_rollup").read()
    except OSError:
        return None
    d = {}
    for line in txt.splitlines():
        m = re.match(r"(\w+):\s+(\d+) kB", line)
        if m:
            d[m.group(1)] = int(m.group(2))
    return d


def nthreads(pid):
    try:
        for line in open(f"/proc/{pid}/status"):
            if line.startswith("Threads:"):
                return int(line.split()[1])
    except OSError:
        pass
    return None


def killgroup(p):
    try:
        os.killpg(p.pid, signal.SIGKILL)
    except OSError:
        pass
    try:
        p.wait(timeout=30)
    except Exception:
        pass


def say(*a):
    print(*a, flush=True)


def section(name):
    def deco(fn):
        def wrapped():
            if name not in SECTIONS:
                return
            say(f"=================== section {name}")
            t0 = time.time()
            try:
                R["sections"][name] = fn()
            except Exception as ex:  # noqa: BLE001
                R["sections"][name] = {"error": repr(ex)[:300]}
                say(f"SECTION {name} ERROR {ex!r}")
            R["sections"].setdefault(name, {})["section_seconds"] = round(time.time() - t0, 1)
        wrapped.section = name
        return wrapped
    return deco


# --------------------------------------------------------------------------------- the tools
def tools():
    rust = T / "tools/rust/package"
    cargo = T / "tools/cargo/package"
    ing = T / "ingest/files"
    t = {}
    if (rust / "bin/rustc.wasm").exists():
        t["rustc"] = dict(path=rust / "bin/rustc.wasm", flags=["--stack-size", "33554432", "--volume", f"{rust}:/rust", "--env", "RUSTC_SYSROOT=/rust"], args=["--version"], env={}, pure=True)
    if (cargo / "bin/cargo.wasm").exists():
        t["cargo"] = dict(path=cargo / "bin/cargo.wasm", flags=["--stack-size", "33554432", "--env", "HOME=/tmp"], args=["--version"], env={}, pure=True)
    if (T / "tools/node-quickjs.webc").exists():
        t["node-quickjs"] = dict(path=T / "tools/node-quickjs.webc", flags=[], args=["-e", "console.log(6*7)"], env={}, pure=False, entry="node")
    for name, args in (("jq", ["-n", "6*7"]), ("awk", ["BEGIN{print 6*7}"])):
        for f in sorted(ing.glob(f"{name}-*.wasm")) if ing.exists() else []:
            t[name] = dict(path=f, flags=[], args=args, env={}, pure=True)
    return t


# --------------------------------------------------------------------------------- compile
@section("compile")
def sec_compile():
    res = {}
    for tool, d in tools().items():
        for eng in ENGINES:
            key = f"{tool}/{eng}"
            r = {"module_bytes": os.path.getsize(d["path"])}
            if d.get("pure", True):
                outp = T / f"compiled-{tool}-{eng}.wasmu"
                for extra in ([], ["--enable-threads"], ["--enable-all"]):
                    c = run([W, "compile", f"--{eng}", *extra, "-o", str(outp), str(d["path"])], timeout=1500)
                    if c["rc"] == 0 and outp.exists():
                        r["compile_s"] = round(c["wall"], 2)
                        r["compile_maxrss_mb"] = round(c.get("maxrss_mb", 0), 0)
                        r["artifact_bytes"] = outp.stat().st_size
                        if extra:
                            r["compile_flags"] = extra
                        break
                    r["compile_error"] = cap(c["out"], 200)
                if outp.exists():
                    outp.rename(str(outp) + ".done")
            wd = freshdir(f"c-{tool}-{eng}")
            # the webc of node-quickjs imports wasm_c_api_v0: Wasmer wires that in only when no engine is named on the command line
            cmd = wcmd(None if (tool == "node-quickjs" and eng == "cranelift") else eng, d["path"], d["args"], d["flags"], d.get("entry"))
            env = {"WASMER_DIR": str(wd), **d["env"]}
            cold = run(cmd, env=env, timeout=1800)
            r["cold_run_s"] = round(cold["wall"], 2)
            r["cold_rc"] = cold["rc"]
            r["cold_maxrss_mb"] = round(cold.get("maxrss_mb", 0), 0)
            r["cold_telemetry"] = {k: cold.get(k) for k in ("wall_s", "cpu_user_s", "cpu_sys_s", "rss_peak_mb", "page_faults", "bytes_read", "bytes_written")}
            if cold["rc"] != 0:
                r["cold_error"] = cap(cold["out"], 200)
            r["cache_bytes_after_cold"] = dirsize(wd / "cache") if (wd / "cache").exists() else dirsize(wd)
            warm = [run(cmd, env=env, timeout=600, sample=(i == 0)) for i in range(5)]
            ws = [w["wall"] for w in warm if w["rc"] == 0]
            if ws:
                r["warm_run_s"] = {"p50": round(pct(ws, 50), 3), "min": round(min(ws), 3), "max": round(max(ws), 3)}
                r["warm_maxrss_mb"] = round(max(w.get("maxrss_mb", 0) for w in warm), 0)
                r["warm_telemetry"] = {k: warm[0].get(k) for k in ("wall_s", "cpu_user_s", "cpu_sys_s", "rss_peak_mb", "threads_peak", "page_faults", "bytes_read", "bytes_written")}
                r["warm_telemetry"]["files_opened"] = files_opened(cmd, env)
            res[key] = r
            say(f"RESULT | engine compile | {key} | module {r['module_bytes'] >> 20} MiB | compile {r.get('compile_s')} s | artifact {r.get('artifact_bytes', 0) >> 20} MiB | cold run {r['cold_run_s']} s | warm {r.get('warm_run_s')} | cache {r['cache_bytes_after_cold'] >> 20} MiB | {r.get('cold_error', '')}")
    return res


# --------------------------------------------------------------------------------- latency
@section("latency")
def sec_latency():
    res = {}
    if not (C / "empty.wasm").exists():
        return {"error": "no empty.wasm (wasixcc missing)"}
    nat = C / "empty-native"
    if not nat.exists():
        subprocess.run(["gcc", "-O2", "-o", str(nat), str(C / "empty.c")], check=False)
    v = []
    for _ in range(300):
        t0 = time.perf_counter()
        subprocess.run([str(nat)])
        v.append((time.perf_counter() - t0) * 1e3)
    res["native"] = {k: round(x, 3) for k, x in stats(v).items()}
    say(f"RESULT | engine latency | native empty program | p50 {res['native']['p50']} ms p99 {res['native']['p99']} ms")
    for eng in ENGINES:
        empty = mod("empty", eng)
        ok, err = usable(eng, empty)
        if not ok:
            res[eng] = {"error": err}
            say(f"RESULT | engine latency | {eng} | FAIL {err}")
            continue
        cold = []
        for i in range(10):
            wd = freshdir(f"lat-cold-{eng}-{i}")
            r = run(wcmd(eng, empty), env={"WASMER_DIR": str(wd)})
            cold.append(r["wall"] * 1e3)
        wd = freshdir(f"lat-warm-{eng}")
        env = dict(os.environ, WASMER_DIR=str(wd))
        subprocess.run(wcmd(eng, empty), env=env)  # fill the cache
        warm = []
        for _ in range(300):
            t0 = time.perf_counter()
            subprocess.run(wcmd(eng, empty), env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            warm.append((time.perf_counter() - t0) * 1e3)
        res[eng] = {"cold_ms": {k: round(x, 1) for k, x in stats(cold).items()}, "warm_ms": {k: round(x, 1) for k, x in stats(warm).items()}}
        say(f"RESULT | engine latency | {eng} | cold p50 {res[eng]['cold_ms']['p50']} ms max {res[eng]['cold_ms']['max']} ms | warm p50 {res[eng]['warm_ms']['p50']} ms p99 {res[eng]['warm_ms']['p99']} ms")
    return res


# --------------------------------------------------------------------------------- memory
def sum_group(pids):
    tot = {"Rss": 0, "Pss": 0, "Pss_Anon": 0, "Pss_File": 0, "alive": 0}
    for pid in pids:
        d = smaps(pid)
        if not d:
            continue
        tot["alive"] += 1
        for k in ("Rss", "Pss", "Pss_Anon", "Pss_File"):
            tot[k] += d.get(k, 0)
    return tot


@section("memory")
def sec_memory():
    res = {"separate": {}, "one_process": {}}
    if not (C / "sleeper.wasm").exists():
        return {"error": "no sleeper.wasm"}
    for eng in ENGINES:
        sleeper, spawner = mod("sleeper", eng), mod("spawner", eng)
        ok, err = usable(eng, sleeper)
        if not ok:
            res["separate"][f"{eng}/all"] = {"skipped": err}
            say(f"RESULT | engine memory | {eng} | FAIL {err}")
            continue
        per = None
        for n in (1, 10, 100, 1000):
            if eng != ENGINES[0] and n > 100:
                continue
            avail = meminfo()["MemAvailable"]
            if per and n * per * 1.15 > avail * 0.8:
                res["separate"][f"{eng}/{n}"] = {"skipped": f"projected {n * per // 1024} MiB of {avail // 1024} MiB available"}
                say(f"RESULT | engine memory | separate processes {eng} N={n} | skipped, projected {n * per // 1024} MiB, available {avail // 1024} MiB")
                continue
            wd = freshdir(f"mem-{eng}")
            env = dict(os.environ, WASMER_DIR=str(wd))
            procs = []
            before = meminfo()["MemAvailable"]
            t0 = time.perf_counter()
            for i in range(n):
                procs.append(subprocess.Popen(wcmd(eng, sleeper), env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True))
                if i == 0:
                    time.sleep(3)  # the first start fills the cache
            time.sleep(min(60, 3 + n * 0.08))
            tot = sum_group([p.pid for p in procs])
            used = (before - meminfo()["MemAvailable"]) // 1024
            tspan = time.perf_counter() - t0
            for p in procs:
                killgroup(p)
            alive = tot["alive"] or 1
            entry = {"n": n, "alive": tot["alive"], "rss_mb_total": tot["Rss"] // 1024, "pss_mb_total": tot["Pss"] // 1024, "rss_mb_per": round(tot["Rss"] / alive / 1024, 1),
                     "pss_mb_per": round(tot["Pss"] / alive / 1024, 1), "pss_file_mb_total": tot["Pss_File"] // 1024, "system_used_mb": used, "start_all_s": round(tspan, 1)}
            res["separate"][f"{eng}/{n}"] = entry
            per = max(per or 0, tot["Rss"] // alive)
            say(f"RESULT | engine memory | separate processes {eng} N={n} | alive {tot['alive']} | RSS {entry['rss_mb_per']} MiB each, PSS {entry['pss_mb_per']} MiB each | system used {used} MiB | {entry['start_all_s']} s")
        # N instances in one process: a WASIX program that spawns N children
        if not spawner.exists():
            continue
        for n in (1, 10, 100, 1000):
            if eng != ENGINES[0] and n > 100:
                continue
            avail = meminfo()["MemAvailable"]
            wd = freshdir(f"mem1-{eng}")
            env = dict(os.environ, WASMER_DIR=str(wd))
            t0 = time.perf_counter()
            p = subprocess.Popen(wcmd(eng, spawner, [n, "/app/" + sleeper.name], ["--volume", f"{C}:/app"]), env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
            spawned = None
            deadline = time.time() + 600
            buf = ""
            os.set_blocking(p.stdout.fileno(), False)
            while time.time() < deadline and p.poll() is None:
                try:
                    chunk = p.stdout.read()
                except Exception:  # noqa: BLE001
                    chunk = None
                if chunk:
                    buf += chunk
                    if "spawned" in buf:
                        spawned = time.perf_counter() - t0
                        break
                time.sleep(0.2)
            time.sleep(3)
            d = smaps(p.pid) or {}
            th = nthreads(p.pid)
            entry = {"n": n, "spawn_report": cap(buf, 120), "time_to_spawned_s": round(spawned, 2) if spawned else None, "rss_mb": d.get("Rss", 0) // 1024, "pss_mb": d.get("Pss", 0) // 1024, "threads": th}
            killgroup(p)
            res["one_process"][f"{eng}/{n}"] = entry
            say(f"RESULT | engine memory | one process {eng} N={n} | {entry['spawn_report']} | RSS {entry['rss_mb']} MiB, PSS {entry['pss_mb']} MiB | threads {th} | spawned in {entry['time_to_spawned_s']} s")
            if spawned is None:
                break
    return res


# --------------------------------------------------------------------------------- threads
@section("threads")
def sec_threads():
    t = tools().get("rustc")
    if not t:
        return {"error": "no rustc"}
    work = T / "work/threads"
    work.mkdir(parents=True, exist_ok=True)
    (work / "hello.rs").write_text('fn main() { println!("hello"); }\n')
    res = {"wasm": {}, "native": {}}
    ns = [n for n in (1, 2, 4, 8, 16) if n <= NCPU * 2]
    for eng in ENGINES:
        wd = freshdir(f"thr-{eng}")
        base = [W, "run", f"--{eng}", *t["flags"], "--volume", f"{work}:/work", str(t["path"]), "--", "/work/hello.rs", "--target", "wasm32-wasip1", "--emit=obj", "-C", "opt-level=1", "-C", "codegen-units=1"]
        env = dict(os.environ, WASMER_DIR=str(wd))
        first = subprocess.run(base + ["-o", "/work/warm.o"], env=env, capture_output=True, text=True)  # fills the cache
        if first.returncode != 0:
            res["wasm"][eng] = {"error": cap(first.stdout + first.stderr, 200)}
            say(f"RESULT | engine threads | {eng} | FAIL {res['wasm'][eng]['error']}")
            continue
        for n in ns:
            walls = []
            for rep in range(3):
                t0 = time.perf_counter()
                ps = [subprocess.Popen(base + ["-o", f"/work/o{i}.o"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) for i in range(n)]
                rcs = [p.wait() for p in ps]
                walls.append((time.perf_counter() - t0, sum(1 for x in rcs if x != 0)))
            w = sorted(x[0] for x in walls)[1]
            res["wasm"][f"{eng}/{n}"] = {"n": n, "wall_s": round(w, 2), "runs_per_s": round(n / w, 3), "failed": max(x[1] for x in walls)}
            say(f"RESULT | engine threads | {eng} N={n} parallel rustc | wall {w:.2f} s | {n / w:.2f} runs/s | failed {max(x[1] for x in walls)}")
    for n in ns:
        walls = []
        for rep in range(3):
            t0 = time.perf_counter()
            ps = [subprocess.Popen(["rustc", str(work / "hello.rs"), "--target", "wasm32-wasip1", "--emit=obj", "-C", "opt-level=1", "-C", "codegen-units=1", "-o", str(work / f"n{i}.o")], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) for i in range(n)]
            [p.wait() for p in ps]
            walls.append(time.perf_counter() - t0)
        w = sorted(walls)[1]
        res["native"][str(n)] = {"n": n, "wall_s": round(w, 2), "runs_per_s": round(n / w, 3)}
        say(f"RESULT | engine threads | native rustc N={n} parallel | wall {w:.2f} s | {n / w:.2f} runs/s")
    return res


# --------------------------------------------------------------------------------- fork
@section("fork")
def sec_fork():
    if not (C / "forker-noeh.wasm").exists():
        return {"error": "no forker-noeh.wasm (fork() is not in the exception-handling build of the libc)"}
    res = {}
    for eng in ENGINES:
        f = mod("forker", eng, noeh=True)
        ok, err = usable(eng, f)
        if not ok:
            res[eng] = {"error": err}
            say(f"RESULT | engine fork | {eng} | FAIL {err}")
            continue
        wd = freshdir(f"fork-{eng}")
        env = {"WASMER_DIR": str(wd)}
        run(wcmd(eng, f, [1]), env=env)
        for mb in (1, 10, 100):
            fk, tot, bad = [], [], 0
            for _ in range(5):
                r = run(wcmd(eng, f, [mb]), env=env, timeout=300)
                m = re.search(r"fork_call_ms=([\d.]+) until_child_reaped_ms=([\d.]+) child_exit=(\d+)", r["out"])
                if m and m.group(3) == "0":
                    fk.append(float(m.group(1))); tot.append(float(m.group(2)))
                else:
                    bad += 1
                    last = cap(r["out"], 160)
            res[f"{eng}/{mb}MB"] = {"fork_call_ms_p50": round(pct(fk, 50), 2) if fk else None, "until_reaped_ms_p50": round(pct(tot, 50), 2) if tot else None, "failed": bad, "error": last if bad else ""}
            say(f"RESULT | engine fork | {eng} {mb} MB | fork() {res[f'{eng}/{mb}MB']['fork_call_ms_p50']} ms | until child reaped {res[f'{eng}/{mb}MB']['until_reaped_ms_p50']} ms | failed {bad}")
    return res


# --------------------------------------------------------------------------------- journal
@section("journal")
def sec_journal():
    if not (C / "warm-noeh.wasm").exists():
        return {"error": "no warm-noeh.wasm"}
    hlp = subprocess.run([W, "run", "--help"], capture_output=True, text=True).stdout
    res = {"journal_flags_in_help": "--journal-writable" in hlp, "trigger_help": cap("; ".join(l.strip() for l in hlp.splitlines() if "snapshot" in l.lower()), 400)}
    if not res["journal_flags_in_help"]:
        say("RESULT | engine journal | this build has no journal flags in `wasmer run --help`")
        return res
    triggers = [["--snapshot-on", "idle"], ["--snapshot-on", "bootstrap"], ["--snapshot-on", "non-deterministic-call"], ["--snapshot-on", "first-environ"], ["--snapshot-on", "periodic-interval", "--snapshot-period", "500"]]
    for eng in ENGINES:
        warm = mod("warm", eng, noeh=True)
        ok, err = usable(eng, warm)
        if not ok:
            res[eng] = {"error": err}
            say(f"RESULT | engine journal | {eng} | FAIL {err}")
            continue
        wd = freshdir(f"jr-{eng}")
        env = {"WASMER_DIR": str(wd)}
        run(wcmd(eng, warm), env=env)
        base = run(wcmd(eng, warm), env=env)
        res[eng] = {"plain_run_s": round(base["wall"], 2), "variants": {}}
        for tr in triggers:
            key = " ".join(tr)
            jf = T / f"journal-{eng}-{key.replace(' ', '_')}.log"
            rec = run([W, "run", f"--{eng}", "--journal-writable", str(jf), *tr, "--stop-after-snapshot", str(warm)], env=env, timeout=120)
            size = jf.stat().st_size if jf.exists() else 0
            v = {"record_run_s": round(rec["wall"], 2), "record_rc": rec["rc"], "journal_bytes": size, "record_out": cap(rec["out"], 160)}
            if size:
                walls = []
                for _ in range(3):
                    r = run([W, "run", f"--{eng}", "--journal", str(jf), str(warm)], env=env, timeout=120)
                    walls.append(r["wall"])
                v.update(restore_run_s_p50=round(pct(walls, 50), 2), restore_rc=r["rc"], restore_out=cap(r["out"], 200))
            res[eng]["variants"][key] = v
            say(f"RESULT | engine journal | {eng} {key} | plain {res[eng]['plain_run_s']} s | record {v['record_run_s']} s rc {rec['rc']} journal {size} bytes | restore {v.get('restore_run_s_p50')} s | {v.get('restore_out', v['record_out'])}")
    return res


# --------------------------------------------------------------------------------- cpu
def parse_ms(out, key="ms"):
    m = re.search(rf"\b{key}=([\d.]+)", out)
    return float(m.group(1)) if m else None


@section("cpu")
def sec_cpu():
    res = {}
    for name, nat, wasm0 in (("rust hash loop", C / "hash-native", C / "hash.wasm"), ("C quicksort (own code)", C / "sort-native", C / "sort.wasm")):
        if not nat.exists() or not wasm0.exists():
            res[name] = {"error": "missing binary"}
            continue
        nv = []
        for _ in range(5):
            r = run([str(nat)])
            v = parse_ms(r["out"])
            if v:
                nv.append(v)
        nmed = pct(nv, 50)
        entry = {"native_ms_p50": nmed}
        for eng in ENGINES:
            wasm = mod("sort", eng) if wasm0.name == "sort.wasm" else wasm0
            wd = freshdir(f"cpu-{eng}")
            env = {"WASMER_DIR": str(wd)}
            first = run(wcmd(eng, wasm), env=env)
            if first["rc"] != 0:
                entry[eng] = {"error": cap(first["out"], 160)}
                continue
            wv = []
            for _ in range(5):
                v = parse_ms(run(wcmd(eng, wasm), env=env)["out"])
                if v:
                    wv.append(v)
            if wv and nmed:
                entry[eng] = {"wasm_ms_p50": round(pct(wv, 50), 1), "ratio": round(pct(wv, 50) / nmed, 2)}
        res[name] = entry
        say(f"RESULT | engine cpu | {name} | native {nmed} ms | " + " | ".join(f"{e} {entry.get(e, {}).get('wasm_ms_p50', entry.get(e, {}).get('error'))} ms ratio {entry.get(e, {}).get('ratio')}" for e in ENGINES))
    return res


# --------------------------------------------------------------------------------- fs
@section("fs")
def sec_fs():
    ds = T / "fs"
    tree = ds / "tree"
    if not tree.exists():
        for d in range(500):
            p = tree / f"d{d:03d}"
            p.mkdir(parents=True, exist_ok=True)
            for f in range(100):
                (p / f"f{f:03d}").write_bytes(b"x")
        with open(ds / "big.bin", "wb") as fh:
            chunk = os.urandom(1 << 20)
            for _ in range(1024):
                fh.write(chunk)
    res = {}
    fsn, fsw = C / "fsbench-native", C / "fsbench.wasm"

    def parse(out):
        m = re.search(r"FS create_ms=(\d+) delete_ms=(\d+) walk_ms=(\d+) walked=(\d+) hash_ms=(\d+) hashed_bytes=(\d+)", out)
        return {"create_100k_ms": int(m.group(1)), "delete_100k_ms": int(m.group(2)), "walk_ms": int(m.group(3)), "walked_files": int(m.group(4)), "hash_1GB_ms": int(m.group(5)), "hashed_bytes": int(m.group(6))} if m else {"error": cap(out, 200)}
    for _ in range(2):
        r = run([str(fsn), str(ds)], timeout=900)
    res["native"] = parse(r["out"])
    say(f"RESULT | engine fs | native | {res['native']}")
    if fsw.exists():
        for eng in ENGINES:
            wd = freshdir(f"fs-{eng}")
            r = run(wcmd(eng, fsw, [ "/data"], ["--volume", f"{ds}:/data"]), env={"WASMER_DIR": str(wd)}, timeout=1800)
            res[eng] = parse(r["out"])
            if "error" not in res[eng] and "error" not in res["native"]:
                res[eng]["ratio"] = {k: round(res[eng][k] / max(res["native"][k], 1), 1) for k in ("create_100k_ms", "delete_100k_ms", "walk_ms", "hash_1GB_ms")}
            say(f"RESULT | engine fs | {eng} | {res[eng]}")
    # cargo fetch of about 200 crates: native, then the store cargo
    proj = T / "work/fetch"
    (proj / "src").mkdir(parents=True, exist_ok=True)
    (proj / "src/main.rs").write_text("fn main() {}\n")
    (proj / "Cargo.toml").write_text('[package]\nname = "fetchtest"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nreqwest = { version = "0.12", features = ["json", "blocking"] }\ntokio = { version = "1", features = ["full"] }\nclap = { version = "4", features = ["derive"] }\nserde_json = "1"\nregex = "1"\nrayon = "1"\nchrono = "0.4"\nuuid = { version = "1", features = ["v4"] }\nimage = "0.25"\naxum = "0.7"\n\n[workspace]\n')
    ch = T / "work/cargo-home-native"
    ch.mkdir(parents=True, exist_ok=True)
    gen = run(["cargo", "generate-lockfile"], env={"CARGO_HOME": str(ch)}, cwd=str(proj), timeout=600)
    npk = len(re.findall(r"^\[\[package\]\]", (proj / "Cargo.lock").read_text(), re.M)) if (proj / "Cargo.lock").exists() else 0
    fetch = run(["cargo", "fetch", "--locked"], env={"CARGO_HOME": str(ch)}, cwd=str(proj), timeout=900)
    res["cargo_fetch_native"] = {"packages_in_lock": npk, "wall_s": round(fetch["wall"], 1), "rc": fetch["rc"], "unpacked_mb": round(dirsize(ch / "registry") / 1048576)}
    say(f"RESULT | engine fs | native cargo fetch | {npk} packages | {fetch['wall']:.1f} s | rc {fetch['rc']}")
    c = tools().get("cargo")
    if c:
        chw = T / "work/cargo-home-wasm"
        chw.mkdir(parents=True, exist_ok=True)
        for eng in ENGINES[:1]:
            wd = freshdir(f"cargofetch-{eng}")
            # the store cargo has no TLS of its own: it asks a forward proxy on this runner (only crates.io hosts are allowed)
            px = subprocess.Popen([sys.executable, "-I", str(pathlib.Path(__file__).resolve().parent / "https-proxy.py"), "8899"], stderr=subprocess.DEVNULL)
            time.sleep(1)
            cmd = [W, "run", f"--{eng}", "--stack-size", "33554432", "--net", "--volume", f"{proj}:/work", "--volume", f"{chw}:/home", str(c["path"]), "--env", "HOME=/home", "--env", "CARGO_HOME=/home/cargo",
                   "--env", "https_proxy=http://127.0.0.1:8899", "--env", "http_proxy=http://127.0.0.1:8899", "--", "fetch", "--locked", "--manifest-path", "/work/Cargo.toml"]
            r = run(cmd, env={"WASMER_DIR": str(wd)}, timeout=900)
            px.terminate()
            res["cargo_fetch_wasm"] = {"engine": eng, "wall_s": round(r["wall"], 1), "rc": r["rc"], "unpacked_mb": round(dirsize(chw) / 1048576), "tail": cap(r["out"][-400:], 300)}
            say(f"RESULT | engine fs | store cargo fetch ({eng}) | {r['wall']:.1f} s | rc {r['rc']} | {res['cargo_fetch_wasm']['tail']}")
    return res


# --------------------------------------------------------------------------------- mem64
def leb(n, signed):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if (signed and ((n == 0 and not b & 0x40) or (n == -1 and b & 0x40))) or (not signed and n == 0):
            out.append(b)
            return bytes(out)
        out.append(b | 0x80)


def sect(i, payload):
    return bytes([i]) + leb(len(payload), False) + payload


def wasm64(body):
    mod = b"\0asm\1\0\0\0"
    mod += sect(1, b"\x01\x60\x00\x00")
    mod += sect(3, b"\x01\x00")
    mod += sect(5, b"\x01\x04\x01")  # one memory, flags 0x04 = memory64 without maximum, minimum 1 page
    mod += sect(7, b"\x02" + b"\x06memory\x02\x00" + b"\x06_start\x00\x00")
    code = b"\x00" + body + b"\x0b"
    mod += sect(10, b"\x01" + leb(len(code), False) + code)
    return mod


@section("mem64")
def sec_mem64():
    d = T / "work/mem64"
    d.mkdir(parents=True, exist_ok=True)
    i64 = lambda n: b"\x42" + leb(n, True)  # noqa: E731
    i32 = lambda n: b"\x41" + leb(n, True)  # noqa: E731
    small = wasm64(b"")
    # memory.grow by 65537 pages (4 GiB + 64 KiB) must not return -1; store and load at 4 GiB; trap on any mismatch
    big = wasm64(i64(65537) + b"\x40\x00" + i64(-1) + b"\x51\x04\x40\x00\x0b" + i64(1 << 32) + i32(42) + b"\x36\x02\x00" + i64(1 << 32) + b"\x28\x02\x00" + i32(42) + b"\x47\x04\x40\x00\x0b")
    (d / "m64-small.wasm").write_bytes(small)
    (d / "m64-big.wasm").write_bytes(big)
    hlp = subprocess.run([W, "run", "--help"], capture_output=True, text=True).stdout
    engines = list(ENGINES) + (["llvm"] if "--llvm" in hlp else [])
    res = {}
    for eng in engines:
        for flag in ([], ["--enable-memory64"], ["--enable-all"]):
            for name in ("m64-small.wasm", "m64-big.wasm"):
                r = run([W, "run", f"--{eng}", *flag, str(d / name)], env={"WASMER_DIR": str(freshdir(f"m64-{eng}"))}, timeout=300)
                key = f"{eng}/{' '.join(flag) or 'default flags'}/{name}"
                res[key] = {"rc": r["rc"], "out": cap(r["out"], 160)}
                say(f"RESULT | engine mem64 | {key} | rc {r['rc']} | {cap(r['out'], 140)}")
    ok = [k for k, v in res.items() if v["rc"] == 0 and k.endswith("m64-big.wasm")]
    small_ok = [k for k, v in res.items() if v["rc"] == 0 and k.endswith("m64-small.wasm")]
    res["answer"] = (f"yes: a memory64 module runs ({len(small_ok)} of {len(res) // 2} engine/flag settings)" + (f"; the 4 GiB test passes with {', '.join(k.rsplit('/', 1)[0] for k in ok)}" if ok else "; the 4 GiB test does not pass anywhere")) if small_ok else "no: no engine in this build runs a wasm64 module"
    say(f"RESULT | engine mem64 | ANSWER | {res['answer']}")
    return res


# --------------------------------------------------------------------------------- output
def markdown():
    m = R["machine"]
    L = [f"# Suite engine, run {RUN_ID}, {m['arch']}", "", f"{m['cpu']}, {m['cores']} cores, {m['mem_total_mb']} MiB, kernel {m['kernel']}. {m['wasmer']}, {m['wasmer_kind']}.", ""]
    s = R["sections"]
    if "compile" in s and "error" not in s["compile"]:
        L += ["| Tool / engine | Module MiB | Compile s | Artifact MiB | Cold run s | Warm p50 s |", "|---|---|---|---|---|---|"]
        for k, v in s["compile"].items():
            if isinstance(v, dict) and v.get("cold_rc") not in (0, None):
                L.append(f"| {k} | {v['module_bytes'] >> 20} | n/a | n/a | n/a | n/a: {str(v.get('cold_error', ''))[:70]} |")
            elif isinstance(v, dict):
                L.append(f"| {k} | {v['module_bytes'] >> 20} | {v.get('compile_s', '')} | {v.get('artifact_bytes', 0) >> 20} | {v.get('cold_run_s', '')} | {(v.get('warm_run_s') or {}).get('p50', '')} |")
        L.append("")
    if "latency" in s and "error" not in s["latency"]:
        L += ["| Empty program | cold p50 ms | warm p50 ms | warm p99 ms |", "|---|---|---|---|", f"| native | | {s['latency']['native']['p50']} | {s['latency']['native']['p99']} |"]
        for e in ENGINES:
            if e in s["latency"] and "error" in s["latency"][e]:
                L.append(f"| {e} | {s['latency'][e]['error'][:60]} | | |")
            elif e in s["latency"]:
                L.append(f"| {e} | {s['latency'][e]['cold_ms']['p50']} | {s['latency'][e]['warm_ms']['p50']} | {s['latency'][e]['warm_ms']['p99']} |")
        L.append("")
    if "memory" in s and "error" not in s["memory"]:
        L += ["| Instances | RSS MiB each | PSS MiB each / total |", "|---|---|---|"]
        for k, v in s["memory"]["separate"].items():
            if "skipped" in v:
                L.append(f"| separate {k} | skipped | {v['skipped']} |")
            else:
                L.append(f"| separate {k} | {v['rss_mb_per']} | {v['pss_mb_per']} each, {v['pss_mb_total']} total |")
        for k, v in s["memory"]["one_process"].items():
            L.append(f"| one process {k} | {v['rss_mb']} total | PSS {v['pss_mb']} total, {v['threads']} threads |")
        L.append("")
    for name in ("threads", "fork", "journal", "cpu", "fs", "mem64"):
        if name in s:
            L += [f"## {name}", "", "```", json.dumps(s[name], indent=1)[:3500], "```", ""]
    return "\n".join(L)


def main():
    R["machine"] = machine()
    say(f"machine: {R['machine']}")
    for fn in (sec_compile, sec_latency, sec_memory, sec_threads, sec_fork, sec_journal, sec_cpu, sec_fs, sec_mem64):
        fn()
    name = f"engine-{ARCH}-{RUN_ID}"
    (OUT / f"{name}.json").write_text(json.dumps(R, indent=1))
    (OUT / f"{name}.md").write_text(markdown())
    say(f"written {OUT / (name + '.json')} ({(OUT / (name + '.json')).stat().st_size} bytes)")


main()
