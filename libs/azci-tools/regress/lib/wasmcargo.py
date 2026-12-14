"""Helpers for the cases that build Rust with the cargo and rustc of the tool store (both WebAssembly, run by the engine).
$AZCI_TOOL_RUSTC and $AZCI_TOOL_CARGO are the folders of the two npm packages (needs.tools = ["rustc", "cargo"]).
The guest sees /rust, /cargo, /work (the project), /home and /tmp."""
import hashlib, os, pathlib, resource, subprocess, sys, time

RUST = pathlib.Path(os.environ["AZCI_TOOL_RUSTC"])
CARGO = pathlib.Path(os.environ["AZCI_TOOL_CARGO"])
WORK = pathlib.Path(os.environ["AZCI_WORK"])
WASMER = os.environ["AZCI_WASMER"]
for d in ("proj", "home", "tmp"):
    (WORK / d).mkdir(exist_ok=True)

# -Zroot-dir: a child process starts in "/", so the compiler cannot find a relative source path; with a root folder that holds no sources,
#   cargo passes full paths (cargo-wasm-full-source-paths).
# host.rustflags: the platform of the compiler (wasm32-wasip1-threads) has no std in the package, so build scripts and proc macros are
#   built for wasm32-wasip1 (cargo-wasm-build-scripts-for-wasip1).
FLAGS = ["-Zroot-dir=/azci-none", "-Zhost-config", "-Ztarget-applies-to-host", "--config", "target-applies-to-host=false",
         "--config", 'host.rustflags=["--target","wasm32-wasip1"]']
# cargo-wasm-environment and wasm-rustc-sysroot: no processor count, no file locks, and the compiler cannot find its own library
ENV = ["RUSTC=/rust/bin/rustc.wasm", "RUSTC_SYSROOT=/rust", "CARGO=/cargo/bin/cargo.wasm", "HOME=/home", "CARGO_HOME=/home/cargo", "TMPDIR=/tmp",
       "PATH=/rust/bin:/cargo/bin:/bin", "CARGO_BUILD_TARGET=wasm32-wasip1", "CARGO_BUILD_JOBS=1", "CARGO_INCREMENTAL=0",
       "RUST_MIN_STACK=16777216", "RUSTC_BOOTSTRAP=1"]


def write(path, text):
    p = WORK / "proj" / path
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)


def wrun(module, args, net=False, env=(), timeout=900, compiler="--cranelift", extra_flags=()):
    """Runs a wasm module with the project mounted at /work. Returns (exit code, output, seconds)."""
    cmd = [WASMER, "run", compiler, "--stack-size", "33554432", *extra_flags, *(["--net"] if net else []), str(module),
           "--volume", f"{RUST}:/rust", "--volume", f"{CARGO}:/cargo", "--volume", f"{WORK / 'proj'}:/work",
           "--volume", f"{WORK / 'home'}:/home", "--volume", f"{WORK / 'tmp'}:/tmp"]
    for e in [*ENV, *env]:
        cmd += ["--env", e]
    cmd += ["--", *args]
    t = time.monotonic()
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
        return r.returncode, r.stdout + r.stderr, time.monotonic() - t
    except subprocess.TimeoutExpired as e:
        return 124, ((e.stdout or b"") + (e.stderr or b"")).decode("utf-8", "replace") if isinstance(e.stdout, bytes) else "timeout", time.monotonic() - t


def cargo(args, **kw):
    """Every --config pair of args goes in front of the subcommand with the FLAGS. Cargo reads --config as an option that holds for every subcommand,
    and when it stands both before and after the subcommand only the ones after it count: a --config of the caller would then drop the host.rustflags
    of FLAGS, and the build scripts would be built for wasm32-wasip1-threads, which has no std in the package (E0463, run 49018135578)."""
    config, rest, i = [], [], 0
    while i < len(args):
        if args[i] == "--config" and i + 1 < len(args):
            config += args[i:i + 2]
            i += 2
        else:
            rest.append(args[i])
            i += 1
    return wrun(CARGO / "bin" / "cargo.wasm", [*FLAGS, *config, *rest], **kw)


def build(extra=(), **kw):
    """cargo build --release of /work, offline."""
    return cargo(["build", "--release", "--offline", "--manifest-path", "/work/Cargo.toml", "--target-dir", "/work/target", *extra], **kw)


def run_built(name, **kw):
    return wrun(WORK / "proj" / "target" / "wasm32-wasip1" / "release" / f"{name}.wasm", [], **kw)


def peak_rss_mb():
    """The largest memory of any process this one started and waited for (the engine), in MB."""
    return resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss // 1024


def failed_command(text):
    """The command of the compiler call that failed (the line "process didn't exit successfully: `...`" of cargo), without the --extern and -L
    pairs, in lines of at most 200 characters. Empty when there is no such line."""
    for l in text.splitlines():
        if "process didn't exit successfully: `" in l:
            cmd, keep, skip = l.split("`", 1)[1].rsplit("`", 1)[0].split(" "), [], False
            for part in cmd:
                if skip:
                    skip = False
                elif part in ("--extern", "-L"):
                    skip = True
                else:
                    keep.append(part)
            lines, line = [], ""
            for part in keep:
                if line and len(line) + len(part) > 200:
                    lines.append(line)
                    line = ""
                line = (line + " " + part).strip()
            return "\n".join(lines + [line])
    return ""


def tail(text, n=25):
    cmd = failed_command(text)
    return "\n".join(l[:240] for l in text.splitlines()[-n:]) + ("\nthe failed command, without --extern and -L:\n" + cmd if cmd else "")


def sha256(text):
    return hashlib.sha256(text.encode()).hexdigest()
