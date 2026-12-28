#!/usr/bin/env python3
"""Runs one case of regress/cases against one engine and prints one verdict line.

    regress/run-case.sh [--role ROLE] [--record] [--work DIR] <engine> <case id>

<engine> is a Wasmer binary, or one of the names patched, stock, candidate, which are read from
AZCI_ENGINE_PATCHED, AZCI_ENGINE_STOCK and AZCI_ENGINE_CANDIDATE. The role of a binary that is not named
so is patched (--role changes it).

  patched    our build. A failing case is a REGRESSION (regress-run.sh gives both lines FAILS-ON-BOTH when stock fails the case too).
  stock      the Wasmer release we have patches for, without them.
  candidate  the new Wasmer we want to move to, without our patches (a build that carries them is run with --role patched).

For a case with engine_patch = true, stock and candidate give DROPPABLE (the case passes: the patch can go) or STILL-NEEDED.
A case with a known_gap gives NEWS when it passes where it was known to fail. A case whose needs are not met gives SKIP and says why.
The format of case.toml is in regress/case-format.toml. Needs Python 3.11 or newer (tomllib), or Python 3.10 with the package tomli.
"""
import hashlib, json, os, pathlib, platform, re, shlex, shutil, signal, subprocess, sys, tarfile, time, urllib.request
try:
    import tomllib
except ModuleNotFoundError:  # Python 3.10 (ubuntu-22.04-arm): the same parser under its older name, package python3-tomli
    import tomli as tomllib

ROOT = pathlib.Path(__file__).resolve().parent
TOOLS_JSON = ROOT.parent / "tools.json"
CAP = 20 * 1024 * 1024  # a log is never longer than this


class Skip(Exception):
    pass


class Invalid(Exception):
    pass


def arch():
    m = platform.machine().lower()
    return {"amd64": "x86_64", "x86_64": "x86_64", "arm64": "aarch64", "aarch64": "aarch64"}.get(m, m)


def os_name():
    return {"linux": "linux", "darwin": "macos", "win32": "windows"}.get(sys.platform, sys.platform)


def load_case(case_id):
    d = ROOT / "cases" / case_id
    f = d / "case.toml"
    if not f.is_file():
        raise Invalid(f"no case {case_id!r} ({f} does not exist)")
    c = tomllib.loads(f.read_text())
    for key in ("id", "title", "guards", "kind", "owner", "run", "pass"):
        if key not in c:
            raise Invalid(f"{f}: the key {key!r} is missing")
    if c["id"] != case_id:
        raise Invalid(f"{f}: id {c['id']!r} is not the name of the folder")
    if "command" not in c["run"]:
        raise Invalid(f"{f}: [run] has no command")
    c["_dir"] = d
    return c


# ---------------------------------------------------------------- engines

def resolve_engine(name, role):
    env = {"patched": "AZCI_ENGINE_PATCHED", "stock": "AZCI_ENGINE_STOCK", "candidate": "AZCI_ENGINE_CANDIDATE"}
    if name in env:
        path = os.environ.get(env[name])
        if not path:
            raise Skip(f"{env[name]} is not set")
        return pathlib.Path(path).resolve(), role or name
    p = pathlib.Path(name).resolve()
    if not p.is_file():
        raise Invalid(f"engine {name!r}: no such file")
    return p, role or "patched"


def engine_has(wasmer, feature):
    if feature == "napi":
        out = subprocess.run([str(wasmer), "run", "--help"], capture_output=True, text=True).stdout
        return "experimental-napi" in out
    raise Invalid(f"unknown engine feature {feature!r}")


# ---------------------------------------------------------------- tools

def tool_spec(name):
    for t in json.loads(TOOLS_JSON.read_text())["tools"]:
        if t["name"] == name:
            return t
    return None


def download(url, dest, digest=None, algo="sha256"):
    req = urllib.request.Request(url, headers={"User-Agent": "azci-ingest"})
    h = hashlib.new(algo)
    last = None
    for _ in range(5):
        try:
            with urllib.request.urlopen(req, timeout=120) as r, open(dest, "wb") as out:
                while True:
                    block = r.read(1 << 20)
                    if not block:
                        break
                    h.update(block)
                    out.write(block)
            break
        except Exception as e:  # network: try again
            last = e
            h = hashlib.new(algo)
            time.sleep(5)
    else:
        raise Skip(f"download of {url} failed: {last}")
    if digest and h.hexdigest() != digest:
        raise Skip(f"download of {url}: {algo} is {h.hexdigest()}, tools.json says {digest}")


def platform_key():
    """The key of tools.json for this machine (wasmer.<key>_url, wasixcc.<key>_url): linux_amd64, linux_aarch64, darwin_arm64; None for another machine."""
    return {("linux", "x86_64"): "linux_amd64", ("linux", "aarch64"): "linux_aarch64", ("macos", "aarch64"): "darwin_arm64"}.get((os_name(), arch()))


def fetch_tool(name, tools_dir):
    """The path of a tool: a .webc file, the folder of an npm package, or (wasixcc) its bin folder.
    Raises Skip when this machine cannot have it."""
    tools_dir.mkdir(parents=True, exist_ok=True)
    if name == "wasixcc":
        key = platform_key()
        pin = json.loads(TOOLS_JSON.read_text())["wasixcc"]
        if not key or key + "_url" not in pin:
            raise Skip(f"wasixcc is not pinned for {os_name()} {arch()} (tools.json has {', '.join(k[:-4] for k in pin if k.endswith('_url'))})")
        bin_dir = tools_dir / "wasixcc-bin"
        if not (bin_dir / "wasixcc").exists():
            tgz = tools_dir / "wasixcc.tar.gz"
            download(pin[key + "_url"], tgz, pin[key + "_sha256"])
            dl = tools_dir / "wasixcc-dl"
            dl.mkdir(exist_ok=True)
            with tarfile.open(tgz) as t:
                t.extractall(dl, filter="data")
            env = next(dl.rglob("wasixccenv"))
            bin_dir.mkdir(exist_ok=True)
            subprocess.run([str(env), "install-executables", str(bin_dir)], check=True, capture_output=True)
        # its clang, binaryen and sysroots from the pinned release assets of pin_wasixcc.sh (the same as ingest.sh), not `wasixccenv download-all`;
        # the WASIXCC_* locations go into this process's environment, which every case and setup-wasix.sh inherit
        tc = tools_dir / "wasixcc-toolchain"
        if not (tc / "sysroot" / "sysroot" / "lib" / "wasm32-wasi" / "crt1.o").exists():
            r = subprocess.run(["bash", "-c", '. "$1/pins.sh" && . "$1/pin_wasixcc.sh" && azci_pin_wasixcc "$2"', "pin", str(ROOT.parent), str(tc)],
                               capture_output=True, text=True)
            if r.returncode:
                raise Skip("pin_wasixcc failed: " + ((r.stderr or r.stdout).strip().splitlines() or ["no output"])[-1][:160])
        os.environ.update(WASIXCC_LLVM_LOCATION=str(tc / "llvm"), WASIXCC_BINARYEN_LOCATION=str(tc / "binaryen"), WASIXCC_SYSROOT_PREFIX=str(tc / "sysroot"))
        return bin_dir
    if name == "wasixcc-newest":  # the same compiler with the newest C library of ours (the last row wasix-sysroot-azlin<n>)
        bin_dir = fetch_tool("wasixcc", tools_dir)
        lines = [t["name"].removeprefix("wasix-sysroot-") for t in json.loads(TOOLS_JSON.read_text())["tools"] if t["name"].startswith("wasix-sysroot-")]
        line = max(lines, key=lambda one: int(re.sub(r"\D", "", one)))
        folder = tools_dir / f"wasixcc-{line}"
        if not (folder / "sysroot" / "sysroot" / "lib" / "wasm32-wasi" / "crt1.o").exists():
            r = subprocess.run(["bash", "-c", '. "$1/pins.sh" && . "$1/pin_wasixcc.sh" && azci_pin_wasixcc_line "$2" "$3"', "pin", str(ROOT.parent), line, str(folder)],
                               capture_output=True, text=True)
            if r.returncode:
                raise Skip(f"the C library {line} is not here: " + ((r.stderr or r.stdout).strip().splitlines() or ["no output"])[-1][:160])
        os.environ["WASIXCC_SYSROOT_PREFIX"] = str(folder / "sysroot")
        return bin_dir
    if name == "wasix-toolchain":
        if os_name() != "linux" or arch() not in ("x86_64", "aarch64"):
            raise Skip(f"the WASIX toolchain of the cases is set up for Linux on x86_64 and aarch64, not {os_name()} {arch()}")
        env_sh = tools_dir / "wasix" / "env.sh"
        if not env_sh.exists():
            bin_dir = fetch_tool("wasixcc", tools_dir)
            tag = json.loads(TOOLS_JSON.read_text())["wasix_build"]["toolchain"]
            r = subprocess.run(["bash", str(ROOT / "lib" / "setup-wasix.sh"), str(tools_dir / "wasix"), str(bin_dir), tag], capture_output=True, text=True)
            if r.returncode or not env_sh.exists():
                raise Skip("setting up the WASIX toolchain failed: " + ((r.stderr or r.stdout).strip().splitlines() or ["no output"])[-1][:200])
        return env_sh
    t = tool_spec(name)
    if t is None:
        raise Skip(f"{name} is not a tool of tools.json")
    if t.get("get") == "package":
        f = tools_dir / f"{name}.webc"
        if not f.exists():
            download(t["url"], f, t["sha256"])
        return f
    if t.get("get") == "build" and "archive" in t:
        d = tools_dir / name
        if not (d / "package").exists():
            tgz = tools_dir / f"{name}.tgz"
            download(t["archive"]["url"], tgz, t["archive"]["sha512"], "sha512")
            d.mkdir(exist_ok=True)
            with tarfile.open(tgz) as tf:
                tf.extractall(d, filter="data")
        return d / "package"
    files = os.environ.get("AZCI_FILES")  # the output folder of ingest.sh: <name>-<version>-<target>
    if files:
        found = sorted(pathlib.Path(files).glob(f"{name}-*"))
        if found:
            # a tool with a package (a .webc next to its .wasm) is run through the package: the commands and the entrypoint are in it
            return next((f for f in found if f.suffix == ".webc"), found[0])
    raise Skip(f"{name} is built by ingest.sh from source; set AZCI_FILES to the folder with its file (the tool store has it)")


# ---------------------------------------------------------------- baseline

def baseline_path():
    return ROOT / "baseline.toml"


def load_baseline():
    p = baseline_path()
    return tomllib.loads(p.read_text()) if p.exists() else {"format": 1, "case": {}}


def save_baseline(b):
    lines = ["# The reference of the cases that compare an output hash and a time. Changed only by", "#   regress/run-case.sh --record <engine> <case>",
             "# never by hand and never by a run. seconds and tolerance: a run fails when it takes longer than seconds * (1 + tolerance).", "format = 1", ""]
    for cid in sorted(b.get("case", {})):
        lines.append(f"[case.{cid}]")
        for k, v in b["case"][cid].items():
            lines.append(f"{k} = {json.dumps(v)}")
        lines.append("")
    baseline_path().write_text("\n".join(lines))


# ---------------------------------------------------------------- the run

def subst(text, values):
    for k, v in values.items():
        text = text.replace("{" + k + "}", v)
    return text


def run_shell(script, cwd, env, timeout, log_path):
    """Runs a shell script, kills its whole process group on a timeout. Returns (exit code, seconds, timed out)."""
    t0 = time.monotonic()
    with open(log_path, "ab") as log:
        p = subprocess.Popen(["bash", "-c", script], cwd=cwd, env=env, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
        try:
            code = p.wait(timeout=timeout)
            timed_out = False
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
            p.wait()
            code, timed_out = 124, True
    return code, time.monotonic() - t0, timed_out


def read_capped(path):
    size = path.stat().st_size
    with open(path, "rb") as f:
        if size > CAP:
            f.seek(size - CAP)
        return f.read().decode("utf-8", "replace")


def check(case, out, code, seconds, work, role, baseline):
    """Returns a list of problems; empty when the case passes."""
    p = case["pass"]
    bad = []
    want = p.get("exit", 0)
    if code != want:
        bad.append(f"exit {code}, expected {want}")
    lines = out.splitlines()
    for s in p.get("stdout_has", []):
        if not any(s in l for l in lines):
            bad.append(f"output has no line with {s!r}")
    for s in p.get("stdout_not", []):
        if any(s in l for l in lines):
            bad.append(f"output has a line with {s!r}")
    for f in p.get("file", []):
        path = work / f["path"]
        if f.get("absent"):
            if path.exists():
                bad.append(f"{f['path']} exists")
        elif not path.is_file():
            bad.append(f"{f['path']} is missing")
        elif "content" in f and path.read_text().strip() != f["content"].strip():
            bad.append(f"{f['path']} has other content")
    measures = {m.group(1): float(m.group(2)) for m in re.finditer(r"^MEASURE (\S+) (-?[0-9.]+)\s*$", out, re.M)}
    measures["seconds"] = measures.get("seconds", seconds)
    for m in p.get("measure", []):
        v = measures.get(m["name"])
        if v is None:
            bad.append(f"no MEASURE line for {m['name']}")
            continue
        if "max" in m and v > m["max"]:
            bad.append(f"{m['name']} {v:g} is over {m['max']:g}")
        if "min" in m and v < m["min"]:
            bad.append(f"{m['name']} {v:g} is under {m['min']:g}")
    b = baseline.get("case", {}).get(case["id"])
    if b and role in ("patched", "candidate"):
        h = re.search(r"^HASH (\S+)\s*$", out, re.M)
        if "hash" in b and (not h or h.group(1) != b["hash"]):
            bad.append(f"output hash {h.group(1)[:12] if h else 'missing'} differs from the baseline {b['hash'][:12]}")
        if "seconds" in b and seconds > b["seconds"] * (1 + b.get("tolerance", 1.0)):
            bad.append(f"{seconds:.1f} s is over the baseline {b['seconds']:.1f} s with tolerance {b.get('tolerance', 1.0):g}")
    return bad, measures


def verdict(case, role, passed):
    """-> verdict word and a short comment."""
    gap = case.get("known_gap")
    stock = case.get("stock", {})
    seen = f"stock was {stock['result']} ({stock['seen']})" if stock.get("result") and stock.get("seen") else ""
    if role == "patched":
        if gap:
            return ("NEWS", "passes, known to fail: " + gap) if passed else ("known-gap", gap)
        return ("ok", "") if passed else ("REGRESSION", "")
    if gap:
        return ("NEWS", "passes, known to fail: " + gap) if passed else ("known-gap", gap)
    if case.get("engine_patch"):
        return ("DROPPABLE", "the patch is not needed here; " + seen) if passed else ("STILL-NEEDED", seen)
    return ("ok", "") if passed else ("FAIL" if role == "stock" else "REGRESSION", seen)


def main(argv):
    role = None
    record = False
    work_root = pathlib.Path(os.environ.get("AZCI_WORK", "regress-work")).resolve()
    args = list(argv)
    while args and args[0].startswith("--"):
        a = args.pop(0)
        if a == "--role":
            role = args.pop(0)
        elif a == "--record":
            record = True
        elif a == "--work":
            work_root = pathlib.Path(args.pop(0)).resolve()
        else:
            raise Invalid(f"unknown option {a}")
    if len(args) != 2:
        print(__doc__)
        return 2
    engine_arg, case_id = args
    case = load_case(case_id)
    wasmer, role = resolve_engine(engine_arg, role)
    tools_dir = pathlib.Path(os.environ.get("AZCI_TOOLS_DIR", work_root / "tools"))
    needs = case.get("needs", {})
    if needs.get("skip"):
        raise Skip(needs["skip"])
    if needs.get("arch") and arch() not in needs["arch"]:
        raise Skip(f"needs {'/'.join(needs['arch'])}; this machine is {arch()}")
    if needs.get("os") and os_name() not in needs["os"]:
        raise Skip(f"needs {'/'.join(needs['os'])}; this machine is {os_name()}")
    if needs.get("network") and os.environ.get("AZCI_NO_NETWORK"):
        raise Skip("needs the network; AZCI_NO_NETWORK is set")
    for f in needs.get("engine_features", []):
        if not engine_has(wasmer, f):
            raise Skip(f"this engine has no {f}")
    run_dir = work_root / "cases" / f"{case_id}-{role}-{os.getpid()}"
    run_dir.mkdir(parents=True)
    home = run_dir / "home"
    home.mkdir()
    env = dict(os.environ, WASMER_DIR=str(home), AZCI_WASMER=str(wasmer), AZCI_WORK=str(run_dir), AZCI_CASE=str(case["_dir"]), AZCI_ROLE=role)
    env.pop("GH_TOKEN", None)  # the programs of a case never get the token
    env.pop("GITHUB_TOKEN", None)
    values = {"wasmer": str(wasmer), "work": str(run_dir), "case": str(case["_dir"])}
    for name in needs.get("tools", []):
        path = fetch_tool(name, tools_dir)
        env["AZCI_TOOL_" + re.sub(r"[^A-Za-z0-9]", "_", name).upper()] = str(path)
        values["tool:" + name] = str(path)
        if name in ("wasixcc", "wasixcc-newest"):
            env["PATH"] = f"{path}:{env['PATH']}"
            env.update({k: v for k, v in os.environ.items() if k.startswith("WASIXCC_")})  # the places that fetch_tool has just named
    for k, v in case["run"].get("env", {}).items():
        env[k] = subst(v, values)
    log = run_dir / "output.log"
    log.write_bytes(b"")
    timeout = case["run"].get("timeout", 300)
    if case["run"].get("setup"):
        c, _, _ = run_shell(subst(case["run"]["setup"], values), run_dir, env, timeout, log)
        if c:
            print(f"VERDICT | {case_id} | {role} | FAIL | the setup exited {c} | {run_dir}")
            print(read_capped(log)[-1500:])
            return 1
        log.write_bytes(b"")
    code, seconds, timed_out = run_shell(subst(case["run"]["command"], values), run_dir, env, timeout, log)
    out = read_capped(log)
    bad, measures = check(case, out, code, seconds, run_dir, role, load_baseline())
    if timed_out:
        bad.insert(0, f"killed after {timeout} s")
    word, comment = verdict(case, role, not bad)
    notes = [l[5:].strip() for l in out.splitlines() if l.startswith("NOTE ")]
    shown = {k: v for k, v in measures.items() if k != "seconds"}
    detail = "; ".join(bad) if bad else "passes"
    extra = (" | " + ", ".join(f"{k}={v:g}" for k, v in shown.items())) if shown else ""
    print(f"VERDICT | {case_id} | {role} | {word} | {seconds:.1f} s | {detail}{extra}" + (f" | {comment}" if comment else "") + ("".join(f" | note: {n[:160]}" for n in notes)))
    if bad:
        print("--- last lines of the output of " + case_id)
        print("\n".join(l[:240] for l in out.splitlines()[-25:]))
        print("---")
    if record:
        if bad:
            print("not recorded: the case does not pass")
            return 1
        b = load_baseline()
        entry = b.setdefault("case", {}).setdefault(case_id, {})
        h = re.search(r"^HASH (\S+)\s*$", out, re.M)
        if h:
            entry["hash"] = h.group(1)
        entry["seconds"] = round(seconds, 1)
        entry.setdefault("tolerance", 1.0)
        entry["machine"] = f"{arch()}, {os.cpu_count()} cpus, {platform.platform()}"
        entry["recorded"] = time.strftime("%Y-%m-%d", time.gmtime())
        save_baseline(b)
        print(f"recorded in {baseline_path()}")
    return 1 if word in ("REGRESSION", "FAIL") else 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Skip as s:
        cid = sys.argv[-1]
        role = next((sys.argv[i + 1] for i, a in enumerate(sys.argv) if a == "--role"), None) or (sys.argv[-2] if sys.argv[-2] in ("patched", "stock", "candidate") else "patched")
        print(f"VERDICT | {cid} | {role} | SKIP | {s}")
        sys.exit(0)
    except Invalid as e:
        print(f"INVALID | {e}")
        sys.exit(2)
