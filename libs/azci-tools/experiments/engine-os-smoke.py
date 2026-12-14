#!/usr/bin/env python3
"""engine-os-smoke.py: does the patched Wasmer build and run on this machine, and which patch is the cause when it does not?

A measurement for macOS and Windows runners. Nothing is stored and nothing is uploaded.

    scripts/remote.sh run <full sha> macos-15 \
      'PY=$(command -v python3 || command -v python); "$PY" libs/azci-tools/experiments/engine-os-smoke.py' \
      --artifacts $'azci-out/os-smoke/wasmer-*\nazci-out/os-smoke/*.log\nazci-out/os-smoke/*.json\nazci-out/os-smoke/hello-*'

The steps, each timed. Every step prints one line `RESULT | <step> | <verdict> | <detail>`.
  machine   what the runner is
  patches   the sha384 of each patch file of tools.json (as committed, and as checked out here), then
            `git apply --check` and `git apply` of each, in order, on the pinned commit of Wasmer
  build     the build line of tools.json; when it fails, the same line without napi-v8 (on Windows: V8 only, as the Makefile of Wasmer does); the errors of the
            compiler are matched with the files each patch changes
  smoke     `wasmer --version`, then the first and the second run of a hello module
  stock     macOS arm64 only: the released Wasmer runs the hello module and compiles it with LLVM
  far-call  macOS arm64 only: the regress case arm64-far-call on the engine that was built here
Set OS_SMOKE_STEPS to a comma separated subset to run fewer steps (default: all that apply).
"""
import hashlib, json, os, pathlib, platform, re, shutil, subprocess, sys, tarfile, time, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
OUT = pathlib.Path(os.environ.get("AZCI_OUT", REPO / "azci-out")).resolve() / "os-smoke"
TOOLS = json.loads((REPO / "libs" / "azci-tools" / "tools.json").read_text())
STEPS = [s for s in os.environ.get("OS_SMOKE_STEPS", "machine,patches,build,smoke,stock,far-call").split(",") if s]
EXE = ".exe" if sys.platform == "win32" else ""

# A module that writes `hello from wasm` to standard output: one import (fd_write), no other file needed.
HELLO = bytes.fromhex(
    "0061736d01000000010c0260047f7f7f7f017f60000002230116776173695f736e617073686f745f70726576696577310866645f77726974650000"
    "030201010503010001071302066d656d6f72790200065f737461727400010a1d011b004100410836020041044110360200410141004101411810"
    "001a0b0b16010041080b1068656c6c6f2066726f6d207761736d0a"
)
HELLO_TEXT = "hello from wasm"


def result(step, verdict, detail=""):
    print(f"RESULT | {step} | {verdict} | {detail}", flush=True)


def run(cmd, cwd=None, env=None, timeout=None):
    """(exit code, output, seconds). A command that outlives `timeout` gives exit code 124."""
    began = time.time()
    try:
        p = subprocess.run(cmd, cwd=cwd, env=env, capture_output=True, timeout=timeout)
        text = p.stdout.decode("utf-8", "replace") + p.stderr.decode("utf-8", "replace")
        return p.returncode, text, time.time() - began
    except subprocess.TimeoutExpired as e:
        text = ((e.stdout or b"") + (e.stderr or b"")).decode("utf-8", "replace")
        return 124, text + f"\n(stopped after {timeout} s)", time.time() - began
    except OSError as e:
        return 127, str(e), time.time() - began


def tail(text, lines=40):
    return "\n".join(text.splitlines()[-lines:])


def sha(data, name):
    return hashlib.new(name, data).hexdigest()


def tool(name):
    return next(t for t in TOOLS["tools"] if t["name"] == name)


def bash():
    """The bash of Git on Windows. A plain `bash` there is the one of the Windows Subsystem for Linux (C:\\Windows\\System32\\bash.exe), which has no distribution on a runner."""
    if sys.platform != "win32":
        return "bash"
    git = shutil.which("git")
    candidates = [pathlib.Path(git).resolve().parents[1] / "bin" / "bash.exe"] if git else []
    candidates += [pathlib.Path(r"C:\Program Files\Git\bin\bash.exe"), pathlib.Path(r"C:\Program Files\Git\usr\bin\bash.exe")]
    return next((str(c) for c in candidates if c.is_file()), "bash")


def machine():
    rc, rustc, _ = run(["rustc", "-vV"])
    host = next((l.split()[1] for l in rustc.splitlines() if l.startswith("host:")), "unknown")
    extra = ""
    if sys.platform == "darwin":
        _, brand, _ = run(["sysctl", "-n", "machdep.cpu.brand_string", "hw.ncpu", "hw.memsize"])
        extra = " ".join(brand.split())
    result("machine", "info", f"{platform.platform()} | {platform.machine()} | {os.cpu_count()} cpus | {extra} | rust host {host} | "
           f"python {platform.python_version()} | git {run(['git', '--version'])[1].strip()} | bash {bash()}")
    print(tail(rustc, 12))
    return host


def clone(base, src):
    if not src.exists():
        src.parent.mkdir(parents=True, exist_ok=True)
        rc, text, secs = run(["git", "-c", "core.autocrlf=false", "-c", "core.longpaths=true", "clone", "-q", "--depth", "1", "--recurse-submodules",
                              "--shallow-submodules", "--branch", base["ref"], base["repo"], str(src)], timeout=1800)
        if rc:
            result("clone", "FAIL", f"exit {rc} after {secs:.0f} s: {tail(text, 5)}")
            return False
        result("clone", "ok", f"{secs:.0f} s")
    rc, text, _ = run(["git", "-C", str(src), "checkout", "-q", "--force", base["commit"]])
    head = run(["git", "-C", str(src), "rev-parse", "HEAD"])[1].strip()
    if head != base["commit"]:
        result("clone", "FAIL", f"HEAD is {head}, the pin is {base['commit']}: {tail(text, 3)}")
        return False
    return True


def patch_files(blob):
    """The files a patch changes, from its `+++ b/` lines."""
    return sorted(set(re.findall(r"^\+\+\+ b/(\S+)", blob.decode("utf-8", "replace"), re.M)))


def apply_patches(w, src):
    """Applies every patch in order. Returns {patch file: files it changes} and the list of those that did not apply."""
    folder = OUT / "patches"
    folder.mkdir(parents=True, exist_ok=True)
    touched, failed = {}, []
    env = dict(os.environ, GIT_CEILING_DIRECTORIES=str(src.resolve().parent))
    for p in w["patches"]:
        # The bytes as committed. A checkout that converts line ends changes the file on disk and with it the sha384.
        got = subprocess.run(["git", "-C", str(REPO), "cat-file", "blob", f"HEAD:{p['file']}"], capture_output=True)
        rc, blob = got.returncode, got.stdout
        if rc:
            result(f"patch {p['file']}", "FAIL", "git cannot read the file of HEAD")
            failed.append(p["file"])
            continue
        disk = (REPO / p["file"]).read_bytes()
        committed = sha(blob, "sha384") == p["sha384"]
        on_disk = sha(disk, "sha384") == p["sha384"]
        touched[p["file"]] = patch_files(blob)
        name = pathlib.Path(p["file"]).name
        copy = folder / name
        copy.write_bytes(blob)
        rc, text, _ = run(["git", "apply", "--check", "--verbose", str(copy)], cwd=src, env=env)
        checked = rc == 0 and "Skipped patch" not in text
        applied = False
        if checked:
            rc, text, _ = run(["git", "apply", "--verbose", str(copy)], cwd=src, env=env)
            applied = rc == 0 and "Skipped patch" not in text
        if not applied:
            failed.append(p["file"])
        crlf = b"\r\n" in disk and b"\r\n" not in blob
        result(f"patch {name}", "applied" if applied else "DOES NOT APPLY",
               f"sha384 as committed {'equal' if committed else 'DIFFERENT'}, as checked out {'equal' if on_disk else 'DIFFERENT'}"
               f"{' (the checkout has CRLF line ends)' if crlf else ''}; files: {', '.join(touched[p['file']])}"
               f"{'' if applied else ' | ' + tail(text, 4).replace(chr(10), ' / ')}")
    return touched, failed


def blame(text, touched):
    """Which patch changes the files that the compiler's errors point to."""
    paths = {m.replace("\\", "/") for m in re.findall(r"-->\s+(\S+?):\d+:\d+", text)}
    hits = {}
    for patch, files in touched.items():
        for f in files:
            if any(p == f or p.endswith("/" + f) or f.endswith("/" + p) for p in paths):
                hits.setdefault(patch, []).append(f)
    return paths, hits


def build(w, src, touched):
    line = w["build"][0]
    target = OUT / "target"
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    env.pop("GH_TOKEN", None)
    env.pop("GITHUB_TOKEN", None)
    variants = [("as in tools.json", line)]
    without = line.replace('$([ "$(uname -sm)" = "Linux aarch64" ] || echo ,napi-v8)', "")
    if without != line:
        variants.append(("without napi-v8", without))
    if sys.platform == "win32":
        # Run 49325139724: the build line of tools.json stops at `compile_error!` in the Cranelift and the Singlepass crate ("not supported on Windows. Use the V8 backend
        # instead"). The Makefile of Wasmer 7.6.0 builds the Windows CLI with V8 only, and without napi-v8.
        variants = [("v8 only", "cargo build --release --manifest-path lib/cli/Cargo.toml --no-default-features --features v8 --bin wasmer --locked")]
    for label, text in variants:
        rc, out, secs = run([bash(), "-ec", text], cwd=src, env=env, timeout=3300)
        (OUT / f"build-{label.split()[0]}.log").write_text(out)
        binary = target / "release" / f"wasmer{EXE}"
        if rc == 0 and binary.is_file():
            kept = OUT / f"wasmer-{platform.machine().lower()}-{sys.platform}{EXE}"
            shutil.copy(binary, kept)
            data = kept.read_bytes()
            detail = f"{label}: {secs:.0f} s, {len(data)} bytes, sha256 {sha(data, 'sha256')}"
            if sys.platform == "darwin":
                detail += " | libraries: " + ", ".join(l.split()[0] for l in run(["otool", "-L", str(kept)])[1].splitlines()[1:])
            result("build", "ok", detail)
            return kept, label
        paths, hits = blame(out, touched)
        result("build", "FAIL", f"{label}: exit {rc} after {secs:.0f} s | error files: {sorted(paths)[:12]} | "
               f"patches that change them: {json.dumps(hits)}")
        print(tail(out, 60), flush=True)
    return None, None


def engine_env():
    env = dict(os.environ)
    env.pop("GH_TOKEN", None)
    env.pop("GITHUB_TOKEN", None)
    return env


def smoke(engine):
    hello = OUT / "hello.wasm"
    hello.write_bytes(HELLO)
    rc, out, _ = run([str(engine), "--version"], env=engine_env(), timeout=120)
    result("smoke version", "ok" if rc == 0 else "FAIL", out.strip().replace("\n", " / "))
    for n in ("first", "second"):
        rc, out, secs = run([str(engine), "run", str(hello)], env=engine_env(), timeout=300)
        ok = rc == 0 and HELLO_TEXT in out
        result(f"smoke {n} run", "ok" if ok else "FAIL", f"exit {rc}, {secs:.2f} s, output {out.strip()[:120]!r}")
    if sys.platform == "win32":
        rc, out, secs = run([str(engine), "run", "--v8", str(hello)], env=engine_env(), timeout=300)
        result("smoke --v8", "ok" if rc == 0 and HELLO_TEXT in out else "FAIL", f"exit {rc}, {secs:.2f} s, output {out.strip()[:200]!r}")
        return
    # the same module with the other two engines of the build: they are in the features of the build line
    for flag in ("--singlepass", "--cranelift"):
        rc, out, secs = run([str(engine), "run", flag, "--disable-cache", str(hello)], env=engine_env(), timeout=300)
        ok = rc == 0 and HELLO_TEXT in out
        result(f"smoke {flag[2:]}", "ok" if ok else "FAIL", f"exit {rc}, {secs:.2f} s, output {out.strip()[:120]!r}")


def download(url, digest, to):
    to.parent.mkdir(parents=True, exist_ok=True)
    with urllib.request.urlopen(url, timeout=300) as r, open(to, "wb") as f:
        shutil.copyfileobj(r, f)
    got = hashlib.sha256(to.read_bytes()).hexdigest()
    if got != digest:
        raise RuntimeError(f"{url}: sha256 {got}, expected {digest}")


def stock():
    """The Wasmer of the release for this machine: the same hello module, then a compile with LLVM."""
    pin = TOOLS["wasmer"]
    key = "darwin_arm64"
    if sys.platform != "darwin" or platform.machine().lower() not in ("arm64", "aarch64"):
        result("stock", "skipped", "the release pins of tools.json cover macOS arm64 only")
        return
    folder = OUT / "stock"
    try:
        download(pin[key + "_url"], pin[key + "_sha256"], folder / "wasmer.tar.gz")
        with tarfile.open(folder / "wasmer.tar.gz") as t:
            t.extractall(folder / "x", filter="data")
    except Exception as e:
        result("stock", "FAIL", f"download: {e}")
        return
    engine = folder / "x" / "bin" / "wasmer"
    hello = OUT / "hello.wasm"
    hello.write_bytes(HELLO)
    rc, out, _ = run([str(engine), "--version"], env=engine_env(), timeout=120)
    result("stock version", "ok" if rc == 0 else "FAIL", out.strip().replace("\n", " / "))
    rc, out, secs = run([str(engine), "run", str(hello)], env=engine_env(), timeout=300)
    result("stock first run", "ok" if rc == 0 and HELLO_TEXT in out else "FAIL", f"exit {rc}, {secs:.2f} s")
    # which targets the LLVM of this release can compile for: a small module, the first four bytes say what came out
    for triple in ("aarch64-apple-darwin", "x86_64-apple-darwin", "aarch64-unknown-linux-gnu", "x86_64-unknown-linux-gnu",
                   "x86_64-pc-windows-msvc"):
        made = OUT / f"hello-{triple}.wasmu"
        rc, out, secs = run([str(engine), "compile", str(hello), "-o", str(made), "--llvm", "--target", triple], env=engine_env(), timeout=600)
        detail = f"exit {rc}, {secs:.2f} s"
        if made.is_file():
            data = made.read_bytes()
            detail += f", {len(data)} bytes, sha256 {sha(data, 'sha256')}, starts {data[:4].hex()}"
        else:
            detail += f", {tail(out, 3).replace(chr(10), ' / ')}"
        result(f"stock compile --llvm {triple}", "ok" if rc == 0 and made.is_file() else "FAIL", detail)


def far_call(engine):
    if sys.platform != "darwin" or platform.machine().lower() not in ("arm64", "aarch64"):
        result("far-call", "skipped", "the case needs AArch64")
        return
    rc, out, secs = run([bash(), str(REPO / "libs/azci-tools/regress/run-case.sh"), str(engine), "arm64-far-call"], cwd=REPO,
                        env=dict(engine_env(), AZCI_WORK=str(OUT / "regress-work")), timeout=2400)
    line = next((l for l in out.splitlines() if "arm64-far-call" in l), tail(out, 3))
    result("far-call", "ok" if rc == 0 else "FAIL", f"exit {rc}, {secs:.0f} s | {line.strip()[:300]}")


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    w = tool("wasmer")
    if "machine" in STEPS:
        machine()
    src = OUT / "work" / "wasmer"
    touched = {}
    engine = None
    if "patches" in STEPS or "build" in STEPS:
        if clone(w["base"], src):
            touched, failed = apply_patches(w, src)
            result("patches", "ok" if not failed else "SOME DO NOT APPLY", f"{len(w['patches']) - len(failed)} of {len(w['patches'])} apply; not applied: {failed}")
            if "build" in STEPS:
                engine, label = build(w, src, touched)
    if "smoke" in STEPS and engine:
        smoke(engine)
    if "stock" in STEPS:
        stock()
    if "far-call" in STEPS and engine:
        far_call(engine)
    (OUT / "os-smoke.json").write_text(json.dumps({"machine": platform.platform(), "engine": str(engine)}, indent=1))


if __name__ == "__main__":
    main()
