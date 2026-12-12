"""replay-rustc.py <wasm|native> <cargo -v log> <out json> [<wasmer> <rust package dir> <work dir> <tmp dir>]

Runs again, one after the other, every compiler command that a `cargo build -v` log shows, with `-Z time-passes`, and measures
each: wall time, user and system time, peak memory, and the time of every pass that rustc prints.
The outputs go where they went the first time (the same files are written again). Only rustc runs, not cargo.
wasm: the store's rustc.wasm on Wasmer (the paths of the log are those inside the engine: /rust, /work).
native: the rustc of the toolchain in RUSTUP_TOOLCHAIN (the paths of the log are real paths)."""
import json, os, re, shlex, subprocess, sys, time

mode, log, out = sys.argv[1], sys.argv[2], sys.argv[3]
wasmer, rust_dir, work_dir, tmp_dir = (sys.argv[4:8] + [""] * 4)[:4]
RX = re.compile(r"^(\s*)time:\s+([0-9.]+)(?:;\s+rss:\s*(\d+)MB\s*->\s*(\d+)MB\s*\(\s*([+-]?\d+)MB\))?\s+(.*?)\s*$")
cmds = []
for line in open(log, errors="replace"):
    if "Running `" not in line:
        continue
    cmd = line.split("Running `", 1)[1].rstrip()
    if cmd.endswith("`"):
        cmd = cmd[:-1]
    try:
        toks = shlex.split(cmd)
    except ValueError:
        continue
    env = {}
    i = 0
    while i < len(toks) and re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", toks[i]):
        k, v = toks[i].split("=", 1); env[k] = v; i += 1
    if i >= len(toks):
        continue
    prog, args = toks[i], toks[i + 1:]
    if not (prog.endswith("rustc") or prog.endswith("rustc.wasm")) or "--crate-name" not in args:
        continue
    cmds.append((env, prog, args))
rows = []
only = os.environ.get("REPLAY_ONLY", "")
repeat = int(os.environ.get("REPLAY_REPEAT", "1"))
todo = []
for c in cmds:
    nm_ = c[2][c[2].index("--crate-name") + 1]
    fe_ = ",".join(sorted(c[2][j + 1][9:].strip('"') for j in range(len(c[2]) - 1) if c[2][j] == "--cfg" and c[2][j + 1].startswith("feature=")))
    if only:
        want_name, _, want_feat = only.partition("+")
        if nm_ != want_name or (want_feat and want_feat not in fe_.split(",")):
            continue
    todo += [c] * repeat
for env, prog, args in todo:
    name = args[args.index("--crate-name") + 1]
    kind = args[args.index("--crate-type") + 1] if "--crate-type" in args else "?"
    feats = sorted(args[j + 1] for j in range(len(args) - 1) if args[j] == "--cfg" and args[j + 1].startswith("feature="))
    key = "%s|%s|%s" % (name, kind, ",".join(f[9:].strip('"') for f in feats))
    full = args + ["-Z", "time-passes"]
    e = dict(os.environ)
    if mode == "wasm":
        cmd = [wasmer, "run", "--cranelift", "--stack-size", "33554432", "--volume", rust_dir + ":/rust", "--volume", work_dir + ":/work", "--volume", tmp_dir + ":/tmp",
               "--env", "RUSTC_SYSROOT=/rust", "--env", "RUST_MIN_STACK=16777216", "--env", "RUSTC_BOOTSTRAP=1"]
        for k, v in env.items():
            cmd += ["--env", "%s=%s" % (k, v)]
        cmd += [rust_dir + "/bin/rustc.wasm", "--"] + full
    else:
        e.update(env); e["RUSTC_BOOTSTRAP"] = "1"
        cmd = ["rustc"] + full
    flags = [args[j] + " " + args[j + 1] for j in range(len(args) - 1) if args[j] in ("--emit", "--crate-type", "--target", "--cap-lints", "--edition")]
    flags += [args[j + 1] for j in range(len(args) - 1) if args[j] == "-C" and not args[j + 1].startswith(("metadata=", "extra-filename=", "incremental="))]
    flags += ["incremental" for a in args if a.startswith("incremental=")]
    t0 = time.time()
    p = subprocess.Popen(cmd, env=e, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    data = p.stdout.read().decode("utf-8", "replace")
    _, status, ru = os.wait4(p.pid, 0)
    rc = os.waitstatus_to_exitcode(status)
    wall = time.time() - t0
    passes = {}
    tl = [l for l in data.splitlines() if "time:" in l]
    for l in data.splitlines():
        m = RX.match(l)
        if m:
            ind, t, r0, r1, dr, nm = m.groups()
            d = passes.setdefault(nm, {"s": 0.0, "n": 0, "depth": len(ind)})
            d["s"] += float(t); d["n"] += 1; d["depth"] = min(d["depth"], len(ind))
    rows.append({"crate": name, "kind": kind, "key": key, "flags": flags, "time_lines": len(tl), "sample": tl[:3], "tail": data[-300:] if rc else "", "exit": rc, "wall": round(wall, 3), "user": round(ru.ru_utime, 3), "system": round(ru.ru_stime, 3),
                 "maxrss_mb": ru.ru_maxrss // 1024, "minflt": ru.ru_minflt, "passes": passes})
    print("  %-26s %-10s exit %d wall %6.2f s, user %6.2f, sys %5.2f, %5d MB, %d passes (%d time lines)" % (name, kind, rc, wall, ru.ru_utime, ru.ru_stime, ru.ru_maxrss // 1024, len(passes), len(tl)), flush=True)
    if only:
        print("    flags: %s" % " | ".join(flags), flush=True)
    if len(rows) == 1:
        print("    first output lines: %r" % (data[:240],), flush=True)
tot = {"user": round(sum(r["user"] for r in rows), 2), "system": round(sum(r["system"] for r in rows), 2), "maxrss_mb": max([r["maxrss_mb"] for r in rows] or [0])}
json.dump({"mode": mode, "commands": len(rows), "children_total": tot, "rows": rows}, open(out, "w"))
print("RESULT | phases | replay %s | %d compiler commands, wall %.1f s, user %.1f s, system %.1f s, largest process %d MB" % (
    mode, len(rows), sum(r["wall"] for r in rows), tot["user"], tot["system"], tot["maxrss_mb"]))
