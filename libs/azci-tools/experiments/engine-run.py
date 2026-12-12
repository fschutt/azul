"""engine-run.py <engine> <cmd.json> <repeat> <label> [key=value ...]

Runs one compiler command (from pick_cmd: {"env", "args"}) on one engine and prints one RESULT line per run:
wall, user, system, peak memory (from wait4), the exit code and the first error line.
engines: wasmer (cranelift), wasmer-llvm, wasmer-opt, wasmtime, node, native.
key=value: wasmer=<path> rust=<rustc package dir> work=<workspace dir> tmp=<tmp dir> wasm=<module path>
           wasmtime=<path> cwasm=<precompiled module> node_cfg=<json for node-rustc.mjs> here=<this folder>
           wflags=<more arguments for wasmer run, separated by a space> nflags=<more arguments for node> out=<replacement for --out-dir> extra=<arguments added at the end, separated by a space>"""
import json, os, subprocess, sys, time

engine, cmdfile, repeat, label = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
kv = dict(a.split("=", 1) for a in sys.argv[5:])
cmd = json.load(open(cmdfile))
args = list(cmd["args"])
if "out" in kv and "--out-dir" in args:
    args[args.index("--out-dir") + 1] = kv["out"]
args += kv.get("extra", "").split()
env = dict(cmd["env"])
env.update({"RUSTC_SYSROOT": "/rust", "RUST_MIN_STACK": "16777216", "RUSTC_BOOTSTRAP": "1"})
wasm = kv.get("wasm") or (kv.get("rust", "") + "/bin/rustc.wasm")

def argv():
    if engine in ("wasmer", "wasmer-llvm", "wasmer-opt"):
        flag = "--llvm" if engine == "wasmer-llvm" else "--cranelift"
        a = [kv["wasmer"], "run", flag, "--stack-size", "33554432", "--volume", kv["rust"] + ":/rust", "--volume", kv["work"] + ":/work", "--volume", kv["tmp"] + ":/tmp"]
        a += kv.get("wflags", "").split()
        for k, v in env.items():
            a += ["--env", "%s=%s" % (k, v)]
        return a + [wasm, "--"] + args
    if engine == "wasmtime":
        a = [kv["wasmtime"], "run"] + kv.get("wtopts", "").split() + ["--dir", kv["rust"] + "::/rust", "--dir", kv["work"] + "::/work"]
        for k, v in env.items():
            a += ["--env", "%s=%s" % (k, v)]
        return a + [kv.get("cwasm") or wasm] + args
    if engine == "node":
        cfg = {"args": args, "env": env, "preopens": {"/rust": kv["rust"], "/work": kv["work"]}, "memory": json.loads(kv["memory"])}
        path = kv["node_cfg"]
        json.dump(cfg, open(path, "w"))
        return ["node", "--stack-size=60000", "--max-old-space-size=8192"] + kv.get("nflags", "").split() + [kv["here"] + "/node-rustc.mjs", wasm, path]
    raise SystemExit("unknown engine " + engine)

if "dump" in kv:
    json.dump(argv() if engine != "native" else ["rustc"] + args, open(kv["dump"], "w"))
    sys.exit(0)
for i in range(repeat):
    if engine == "native":
        e = dict(os.environ); e.update(cmd["env"]); e["RUSTC_BOOTSTRAP"] = "1"; e["RUSTUP_TOOLCHAIN"] = "1.98.1"
        a = ["rustc"] + args
    else:
        e = dict(os.environ); a = argv()
    t0 = time.time()
    p = subprocess.Popen(a, env=e, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    data = p.stdout.read().decode("utf-8", "replace")
    _, status, ru = os.wait4(p.pid, 0)
    rc = os.waitstatus_to_exitcode(status)
    wall = time.time() - t0
    msg = ""
    for l in data.splitlines():
        if l.startswith(("error", "Error", "node:", "thread")) or "unknown" in l.lower() or "failed" in l.lower() or "panicked" in l.lower():
            msg = l[:240]; break
    if not msg and rc != 0:
        msg = " | ".join(data.splitlines()[:3])[:240]
    print("RESULT | engines | %s | run %d | wall %.2f s, user %.2f s, system %.2f s, peak %d MB, exit %d | %s" % (label, i + 1, wall, ru.ru_utime, ru.ru_stime, ru.ru_maxrss // 1024, rc, msg), flush=True)
    if rc != 0 and i == 0:
        break
