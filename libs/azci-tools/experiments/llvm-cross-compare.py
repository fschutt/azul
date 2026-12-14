#!/usr/bin/env python3
"""llvm-cross-compare.py: does the stock Wasmer 7.6.0 make the same bytes for one module and one target on every host?

A measurement. Nothing is stored and nothing is uploaded.

    scripts/remote.sh run <full sha> <runner> 'PY=$(command -v python3 || command -v python); "$PY" libs/azci-tools/experiments/llvm-cross-compare.py' \
      --artifacts $'azci-out/llvm-cross/*.json\nazci-out/llvm-cross/*.log'
    python3 libs/azci-tools/experiments/llvm-cross-compare.py --compare <host-a.json> <host-b.json> ...

One run on each of macos-15 (arm64), ubuntu-24.04 (x86_64) and ubuntu-24.04-arm (aarch64). Each host compiles cargo.wasm (the package
@ai-ecoverse/wasi-cargo, the module of the store) with the LLVM backend of the stock release for five targets and the same named CPU baseline (never the CPU of
the host): aarch64-apple-darwin, x86_64-apple-darwin, aarch64-unknown-linux-gnu, x86_64-unknown-linux-gnu, x86_64-pc-windows-msvc. The first target is compiled twice.
Every compile prints one line `RESULT | compile <target> | ...` with the exit code, the seconds, the peak memory of the compiler, the size and the sha256 of the artifact. The
sha256 of every MiB goes to llvm-cross-<host>.json. `--compare` reads those files: for each target, do the hosts agree, and where is the first byte that differs.
Set CROSS_TARGETS to a comma separated subset to run fewer targets."""
import hashlib, json, os, pathlib, platform, shutil, subprocess, sys, tarfile, threading, time, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
OUT = pathlib.Path(os.environ.get("AZCI_OUT", REPO / "azci-out")).resolve() / "llvm-cross"
TARGETS = [t for t in os.environ.get("CROSS_TARGETS", "aarch64-apple-darwin,x86_64-apple-darwin,aarch64-unknown-linux-gnu,x86_64-unknown-linux-gnu,x86_64-pc-windows-msvc").split(",") if t]
V3 = ["sse2", "sse3", "ssse3", "sse4.1", "sse4.2", "popcnt", "avx", "avx2", "bmi", "bmi2", "fma", "lzcnt"]  # the baseline x86-64-v3 of the store
CHUNK = 1 << 20


def result(step, verdict, detail=""):
    print(f"RESULT | {step} | {verdict} | {detail}", flush=True)


def run(cmd, cwd=None, timeout=None):
    """(exit code, output, seconds, peak resident memory in MB of the child). A child that outlives `timeout` is killed and gives a negative exit code."""
    began = time.time()
    try:
        p = subprocess.Popen(cmd, cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    except OSError as e:
        return 127, str(e), 0.0, None
    timer = threading.Timer(timeout, p.kill) if timeout else None
    if timer:
        timer.start()
    out = p.stdout.read()
    _, status, usage = os.wait4(p.pid, 0)
    if timer:
        timer.cancel()
    peak = usage.ru_maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10)  # bytes on macOS, KB on Linux
    return os.waitstatus_to_exitcode(status), out.decode("utf-8", "replace"), time.time() - began, peak


def sha(data, name="sha256"):
    return hashlib.new(name, data).hexdigest()


def stock_key():
    machine = platform.machine().lower()
    if sys.platform == "darwin" and machine in ("arm64", "aarch64"):
        return "darwin_arm64"
    if sys.platform.startswith("linux") and machine in ("x86_64", "amd64"):
        return "linux_amd64"
    if sys.platform.startswith("linux") and machine in ("aarch64", "arm64"):
        return "linux_aarch64"
    return None


def download(url, digest, to):
    to.parent.mkdir(parents=True, exist_ok=True)
    with urllib.request.urlopen(url, timeout=300) as r, open(to, "wb") as f:
        shutil.copyfileobj(r, f)
    got = sha(to.read_bytes())
    if got != digest:
        raise RuntimeError(f"{url}: sha256 {got}, expected {digest}")


def features(target):
    return [x for f in V3 for x in ("-m", f)] if target.startswith("x86_64") else ["-m", "neon"]


def chunks(path):
    h, out = hashlib.sha256(), []
    with open(path, "rb") as f:
        while True:
            block = f.read(CHUNK)
            if not block:
                break
            out.append(sha(block))
            h.update(block)
    return h.hexdigest(), out


def compare(files):
    hosts = {}
    for f in files:
        d = json.loads(pathlib.Path(f).read_text())
        hosts[d["host"]] = d
    targets = sorted({t for d in hosts.values() for t in d["targets"]})
    for t in targets:
        have = {h: d["targets"][t] for h, d in hosts.items() if t in d["targets"] and d["targets"][t].get("sha256")}
        digests = {h: v["sha256"] for h, v in have.items()}
        equal = len(set(digests.values())) == 1 and len(digests) == len(hosts)
        line = ", ".join(f"{h} {v['size']} bytes {v['sha256'][:12]}" for h, v in sorted(have.items()))
        missing = [h for h in hosts if h not in have]
        if equal:
            result(f"compare {t}", "EQUAL", f"{len(hosts)} hosts: {line}")
            continue
        names = sorted(have)
        detail = line + (f" | no artifact from {', '.join(missing)}" if missing else "")
        for i in range(len(names)):
            for j in range(i + 1, len(names)):
                a, b = have[names[i]], have[names[j]]
                if a["sha256"] == b["sha256"]:
                    continue
                first = next((k for k, (x, y) in enumerate(zip(a["chunks"], b["chunks"])) if x != y), min(len(a["chunks"]), len(b["chunks"])))
                detail += f" | {names[i]} against {names[j]}: first differing MiB {first} of {len(a['chunks'])} and {len(b['chunks'])}, sizes {a['size']} and {b['size']}"
        result(f"compare {t}", "DIFFERENT", detail)


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "--compare":
        compare(sys.argv[2:])
        return 0
    key = stock_key()
    host = f"{platform.system().lower()}-{platform.machine().lower()}"
    OUT.mkdir(parents=True, exist_ok=True)
    result("machine", "info", f"{platform.platform()} | {platform.machine()} | {os.cpu_count()} cpus | python {platform.python_version()} | stock key {key}")
    if key is None:
        result("engine", "skipped", "no stock Wasmer 7.6.0 for this machine")
        return 0
    work = OUT / "work"
    work.mkdir(exist_ok=True)
    # the module: the package of the store, as ingest.sh gets it
    rc, out, secs, _ = run(["npm", "pack", "@ai-ecoverse/wasi-cargo@0.99.0-6", "--ignore-scripts"], cwd=work, timeout=600)
    tgz = next(work.glob("*.tgz"), None)
    if rc != 0 or tgz is None:
        result("cargo.wasm", "FAIL", f"npm pack exit {rc}: {out.strip()[-200:]}")
        return 1
    with tarfile.open(tgz) as t:
        t.extractall(work / "pkg", filter="data")
    module = next((work / "pkg").rglob("cargo.wasm"), None)
    if module is None:
        result("cargo.wasm", "FAIL", "the package has no cargo.wasm")
        return 1
    data = module.read_bytes()
    result("cargo.wasm", "ok", f"{len(data)} bytes, sha256 {sha(data)}, npm pack {secs:.0f} s")
    # the engine: the release, with the pin of tools.json
    pin = json.loads((REPO / "libs" / "azci-tools" / "tools.json").read_text())["wasmer"]
    try:
        download(pin[key + "_url"], pin[key + "_sha256"], work / "wasmer.tar.gz")
        with tarfile.open(work / "wasmer.tar.gz") as t:
            t.extractall(work / "w", filter="data")
    except Exception as e:
        result("engine", "FAIL", f"download: {e}")
        return 1
    engine = work / "w" / "bin" / "wasmer"
    rc, out, _, _ = run([str(engine), "--version"], timeout=120)
    result("engine version", "ok" if rc == 0 else "FAIL", out.strip().replace("\n", " / "))
    rc, out, _, _ = run([str(engine), "-vV"], timeout=120)
    result("engine -vV", "info", out.strip().replace("\n", " / ")[:300])
    summary = {"host": host, "cargo_wasm_sha256": sha(data), "engine_sha256": pin[key + "_sha256"], "targets": {}}
    todo = [(t, 1) for t in TARGETS] + ([(TARGETS[0], 2)] if TARGETS else [])
    for target, n in todo:
        made = OUT / f"cargo-{target}-{n}.wasmu"
        rc, out, secs, peak = run([str(engine), "compile", "--llvm", str(module), "-o", str(made), "--target", target, *features(target)], timeout=3000)
        detail = f"exit {rc}, {secs:.0f} s, peak {peak:.0f} MB"
        if rc == 0 and made.is_file():
            digest, parts = chunks(made)
            detail += f", {made.stat().st_size} bytes, sha256 {digest}"
            row = {"size": made.stat().st_size, "sha256": digest, "chunks": parts, "seconds": round(secs, 1)}
            if n == 1:
                summary["targets"][target] = row
            else:
                summary["targets"][target]["second_compile_sha256"] = digest
                detail += f", same as the first compile of this host: {digest == summary['targets'][target]['sha256']}"
            made.unlink()  # 100 MB each: only the hashes are kept
        else:
            detail += f", {out.strip()[-300:]!r}"
            if n == 1:
                summary["targets"][target] = {"exit": rc, "output": out.strip()[-300:]}
        result(f"compile {target}" + (" (second time)" if n == 2 else ""), "ok" if rc == 0 else "FAIL", detail)
    (OUT / f"llvm-cross-{host}.json").write_text(json.dumps(summary, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
