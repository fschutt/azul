"""Helpers for the cases that build Rust with the cargo and rustc of the tool store (both WebAssembly, run by the engine).
$AZCI_TOOL_RUSTC and $AZCI_TOOL_CARGO are their packages (needs.tools = ["rustc", "cargo"]), files that ingest.sh built.
The guest sees the programs of both in /usr/bin, the compiler and its libraries in /rust, /work (the project), /home and /tmp."""
import hashlib, os, pathlib, resource, subprocess, sys, time

RUST = pathlib.Path(os.environ["AZCI_TOOL_RUSTC"])
CARGO = pathlib.Path(os.environ["AZCI_TOOL_CARGO"])
WORK = pathlib.Path(os.environ["AZCI_WORK"])
WASMER = os.environ["AZCI_WASMER"]
for d in ("proj", "home", "tmp"):
    (WORK / d).mkdir(exist_ok=True)

# cargo-wasm-environment: one job at a time, and no incremental compilation, since there are no file locks. A program starts in the folder of PWD.
ENV = ["HOME=/home", "CARGO_HOME=/home/cargo", "TMPDIR=/tmp", "PATH=/usr/bin:/bin", "PWD=/work", "CARGO_BUILD_JOBS=1", "CARGO_INCREMENTAL=0"]


def write(path, text):
    p = WORK / "proj" / path
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(text)


def wrun(module, args, net=False, env=(), timeout=900, compiler="--cranelift", extra_flags=()):
    """Runs a module or a package with the project mounted at /work. Returns (exit code, output, seconds)."""
    cmd = [WASMER, "run", compiler, "--stack-size", "33554432", *extra_flags, *(["--net"] if net else []), str(module),
           "--use", str(RUST), "--volume", f"{WORK / 'proj'}:/work",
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
    return wrun(CARGO, args, **kw)


def build(extra=(), **kw):
    """cargo build --release of /work, offline."""
    return cargo(["build", "--release", "--offline", "--manifest-path", "/work/Cargo.toml", "--target-dir", "/work/target", *extra], **kw)


def run_built(name, **kw):
    return wrun(WORK / "proj" / "target" / "release" / f"{name}.wasm", [], **kw)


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
