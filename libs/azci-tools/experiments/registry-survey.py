#!/usr/bin/env python3
"""registry-survey.py: does a package of the Wasmer registry run under the patched Wasmer of the store?

A check on x86_64 Linux. Nothing is stored and nothing is uploaded. No time is measured.

    scripts/remote.sh run <full sha> ubuntu-24.04 'python3 libs/azci-tools/experiments/registry-survey.py' --artifacts $'azci-out/survey/results.json\nazci-out/survey/results.txt'

The engine is the patched Wasmer of the store for x86_64: the file of the run that built it, checked against the pin of tools.json. WASMER=<path> takes another one.
registry-candidates.json holds the packages (name, package, version, url, sha256, dependencies). Each webc is fetched and checked against its sha256.
Then every probe of PROBES runs as `wasmer run --cranelift <webc> --entrypoint <command> -- <args>`.
A probe that fails with a message about the compiler (exceptions, validation, an unsupported feature) runs once more with --llvm.
A package that depends on another candidate gets that webc as --use.
Every run has no network at all (`unshare -n`), so a package that asks the registry for a dependency fails here. NETLESS=0 turns that off.
A probe is ok when the exit code is one of its codes (default 0) and its text is in the output. A package is ok when every probe is ok.
Each result is one line `RESULT | <name> | <verdict> | <detail>`. SURVEY is a comma separated subset of the names."""
import hashlib
import json
import os
import pathlib
import platform
import re
import shutil
import subprocess
import sys
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
OUT = pathlib.Path(os.environ.get("AZCI_OUT", REPO / "azci-out")).resolve() / "survey"
TOOLS = json.loads((REPO / "libs/azci-tools/tools.json").read_text())
CANDIDATES = json.loads(pathlib.Path(os.environ.get("CANDIDATES", HERE / "registry-candidates.json")).read_text())
TARGET = "x86_64-unknown-linux-gnu"
TIMEOUT = int(os.environ.get("PROBE_TIMEOUT", "900"))
COMPILER_MESSAGE = re.compile(r"(?i)compil|exception|not supported|unsupported|validation|invalid wasm|llvm")

EXT_TEST = (
    'foreach (["sqlite3","pdo_sqlite","mbstring","dom","libxml","json","curl","openssl","zlib","intl","gd","zip","xml","simplexml","fileinfo","iconv","ctype",'
    '"tokenizer","session","filter","hash","pcre","sodium","exif","bcmath","soap","ftp","mysqli","pdo_mysql","pgsql","pdo_pgsql","opcache"] as $e) '
    '{ if (!extension_loaded($e)) { echo "missing $e\\n"; } } '
    '$d = new PDO("sqlite::memory:"); $d->exec("create table t(a)"); $d->exec("insert into t values (42)"); '
    'echo "ok ", $d->query("select a from t")->fetchColumn(), " ", PHP_VERSION, " int", PHP_INT_SIZE, " ", mb_strtoupper("ae"), "\\n";'
)

# name -> probes: (command, [arguments], text that the output must hold or None, exit codes that are ok or None for 0)
PROBES = {
    "php": [("php", ["-v"], "PHP 8.3", None), ("php", ["-m"], "pdo_sqlite", None), ("php", ["-r", EXT_TEST], "ok 42 8.3", None)],
    "go": [("go", ["version"], "go1.25.8", None), ("go", ["env", "GOOS", "GOARCH", "GOROOT"], None, None)],
    "sqlite": [("sqlite3", ["-version"], "3.54.1", None), ("sqlite3", [":memory:", "select 6*7, sqlite_version();"], "42|3.54.1", None)],
    "lua": [("lua", ["-v"], "Lua 5.1", None), ("lua", ["-e", "print(6*7)"], "42", None)],
    "luau": [("luau", ["--help"], None, [0, 1]), ("luau", ["--version"], None, [0, 1])],
    "make": [("make", ["--version"], "GNU Make", None)],
    "patch": [("patch", ["--version"], "GNU patch", None)],
    "diffutils": [("diff", ["--version"], "diffutils", None), ("cmp", ["--version"], "diffutils", None),
                  ("diff3", ["--version"], "diffutils", None), ("sdiff", ["--version"], "diffutils", None)],
    "bzip2": [("bzip2", ["--version"], "bzip2", None)],
    "xz": [("xz", ["--version"], "xz", None)],
    "zip": [("zip", ["-v"], "Zip", None)],
    "unzip": [("unzip", ["-v"], "UnZip", None)],
    "zstd": [("zstd", ["--version"], "zstd", None), ("zstd", ["-b1", "-i1"], None, None)],
    "lz4": [("lz4", ["--version"], "lz4", None)],
    "7zip": [("7zz", ["i"], "7-Zip", None), ("7zz", [], "7-Zip", [0, 1])],
    "openssl": [("openssl", ["version", "-a"], "OpenSSL", None), ("openssl", ["list", "-digest-algorithms"], "SHA", None)],
    "binutils": [("strings", ["--version"], "GNU", None), ("objdump", ["--version"], "GNU", None), ("nm", ["--version"], "GNU", None),
                 ("readelf", ["--version"], "GNU", None), ("ar", ["--version"], "GNU", None)],
    "m4": [("m4", ["--version"], "GNU M4", None)],
    "flex": [("flex", ["--version"], "flex 2.6.4", None)],
    "pkgconf": [("pkgconf", ["--version"], "2.4.3", None)],
    "file": [("file", ["--version"], "file-5.46", None)],
    "rsync": [("rsync", ["--version"], "3.4.1", None)],
    "wget": [("wget", ["--version"], "GNU Wget", None)],
    "tree": [("tree", ["--version"], "tree", None)],
    "xxd": [("xxd", ["-v"], "xxd", None)],
    "gawk": [("gawk", ["--version"], "GNU Awk", None), ("gawk", ["BEGIN { print 6*7 }"], "42", None)],
    "which": [("which", ["--version"], "GNU which", None)],
    "timeout": [("timeout", ["--version"], None, None)],
    "nc": [("nc", ["-h"], None, [0, 1, 2])],
    "openssh": [("ssh", ["-V"], "OpenSSH_9.9", None)],
    "clang-23": [("clang", ["--version"], "clang version", None), ("clang", ["--print-targets"], "wasm32", None)],
    "ripgrep": [("rg", ["--version"], "ripgrep 15.2.1", None)],
    "fd": [("fd", ["--version"], "fd 10.5.1", None)],
    "wasm-opt": [("wasm-opt", ["--version"], "wasm-opt", None)],
    "wabt": [("wasm2wat", ["--version"], "1.0.37", None), ("wat2wasm", ["--version"], "1.0.37", None), ("wasm-strip", ["--version"], "1.0.37", None)],
    "pandoc": [("pandoc", ["--version"], "pandoc", None), ("pandoc", ["--list-output-formats"], "html", None)],
}
lines = []
rows = []


def result(step, verdict, detail=""):
    line = f"RESULT | {step} | {verdict} | {detail}"
    lines.append(line)
    print(line, flush=True)


def file_digest(path, algo):
    h = hashlib.new(algo)
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 22), b""):
            h.update(block)
    return h.hexdigest()


def download(url, to, want):
    to.parent.mkdir(parents=True, exist_ok=True)
    req = urllib.request.Request(url, headers={"User-Agent": "azci-survey"})
    with urllib.request.urlopen(req, timeout=600) as r, open(to, "wb") as f:
        shutil.copyfileobj(r, f)
    got = file_digest(to, "sha256")
    if got != want:
        raise RuntimeError(f"{url}: sha256 {got}, expected {want}")


def gh_download(run_id, name, to):
    to.mkdir(parents=True, exist_ok=True)
    p = subprocess.run(["gh", "run", "download", str(run_id), "--repo", "fschutt/azul", "-n", name, "-D", str(to)], capture_output=True, text=True)
    if p.returncode:
        raise RuntimeError(f"gh run download {run_id}: {p.stderr.strip()[-300:]}")


def engine():
    if os.environ.get("WASMER"):
        path = pathlib.Path(os.environ["WASMER"]).resolve()
        result("engine", "info", f"{path} (WASMER)")
        return path
    pin = next(t for t in TOOLS["tools"] if t["name"] == "wasmer")["engines"][TARGET]
    gh_download(pin["built_in_run"], "remote-Linux", OUT / "engine-run")
    path = next((OUT / "engine-run").rglob(f"wasmer-7.6.0-{TARGET}"), None)
    if path is None:
        sys.exit(f"no engine file in the artifact of run {pin['built_in_run']}")
    got = file_digest(path, "sha384")
    result("engine", "ok" if got == pin["sha384"] else "FAIL",
           f"run {pin['built_in_run']}, {path.stat().st_size} bytes, sha384 {got[:16]} {'equal to' if got == pin['sha384'] else 'DIFFERENT from'} the pin of tools.json")
    path.chmod(0o755)
    return path


def netless():
    """The prefix that takes the network away from a command, or None where the machine cannot."""
    if os.environ.get("NETLESS") == "0" or not shutil.which("unshare") or not shutil.which("sudo"):
        return None
    if subprocess.run(["sudo", "-n", "unshare", "-n", "true"], capture_output=True).returncode:
        return None
    return ["sudo", "-n", "unshare", "-n", "--"]


def shorten(text, head=360, tail=240):
    return text if len(text) <= head + tail + 5 else text[:head] + " ... " + text[-tail:]


def run(cmd, env, prefix):
    full = [*prefix, "env", *[f"{k}={v}" for k, v in env.items() if k in ("WASMER_DIR", "WASMER_CACHE_DIR", "PATH", "HOME")], *cmd] if prefix else cmd
    try:
        p = subprocess.run(full, capture_output=True, env=env, timeout=TIMEOUT, stdin=subprocess.DEVNULL)
        return p.returncode, (p.stdout + p.stderr).decode("utf-8", "replace")
    except subprocess.TimeoutExpired as e:
        return 124, ((e.stdout or b"") + (e.stderr or b"")).decode("utf-8", "replace") + f"\n(timeout after {TIMEOUT} s)"


def probe(wasmer, webc, uses, cache, prefix, entry, args, must, codes):
    """One probe with cranelift, and with llvm when cranelift failed with a message about the compiler. -> the record"""
    env = dict(os.environ, WASMER_DIR=str(OUT / "home"), WASMER_CACHE_DIR=str(cache))
    record = {"command": entry, "args": args, "attempts": []}
    for compiler in ("--cranelift", "--llvm"):
        cmd = [str(wasmer), "run", compiler, *[a for u in uses for a in ("--use", str(u))], str(webc), "--entrypoint", entry, "--", *args]
        rc, text = run(cmd, env, prefix)
        ok = rc in (codes or [0]) and (must is None or must in text)
        record["attempts"].append({"compiler": compiler[2:], "exit": rc, "ok": ok, "output": shorten(text)})
        if ok:
            record["ok"], record["compiler"] = True, compiler[2:]
            return record
        if not COMPILER_MESSAGE.search(text):
            break
    record["ok"], record["compiler"] = False, None
    return record


def main():
    if platform.machine() != "x86_64" or not sys.platform.startswith("linux"):
        sys.exit("x86_64 Linux only: not run on arm64")
    OUT.mkdir(parents=True, exist_ok=True)
    wasmer = engine()
    p = subprocess.run([str(wasmer), "--version"], capture_output=True, text=True, env=dict(os.environ, WASMER_DIR=str(OUT / "home")))
    result("engine version", "ok" if p.returncode == 0 else "FAIL", (p.stdout + p.stderr).strip())
    prefix = netless()
    result("network", "info", "no network for any run (unshare -n)" if prefix else "the runs have the network of the machine: unshare is not usable here")
    wanted = [n for n in os.environ.get("SURVEY", "").split(",") if n]
    needed = {d for c in CANDIDATES if c["name"] in wanted for d in c["dependencies"]}
    files = {}
    for c in CANDIDATES:
        selected = not wanted or c["name"] in wanted
        if not (selected or c["package"] in needed):
            continue
        row = {"name": c["name"], "package": c["package"], "version": c["version"], "size": c["size"], "sha256": c["sha256"],
               "dependencies": list(c["dependencies"]), "probed": selected}
        rows.append(row)
        try:
            webc = OUT / "webc" / f"{c['name']}-{c['version']}.webc"
            download(c["url"], webc, c["sha256"])
            files[c["package"]] = webc
            row["downloaded"] = True
        except Exception as e:  # noqa
            row["downloaded"], row["ok"], row["error"] = False, False, str(e)[:300]
            result(c["name"], "FAIL", f"download: {row['error']}")
            continue
        if not selected:
            continue
        missing = [d for d in c["dependencies"] if d not in files]
        if missing:
            row["ok"] = False
            result(c["name"], "FAIL", "a dependency is no candidate: " + ", ".join(missing))
            continue
        uses = [files[d] for d in c["dependencies"]]
        cache = OUT / "cache" / c["name"]
        row["probes"] = [probe(wasmer, webc, uses, cache, prefix, entry, args, must, codes) for entry, args, must, codes in PROBES.get(c["name"], [])]
        row["ok"] = bool(row["probes"]) and all(r["ok"] for r in row["probes"])
        row["compilers"] = sorted({r["compiler"] for r in row["probes"] if r["compiler"]})
        for r in row["probes"]:
            last = r["attempts"][-1]
            said = [l.strip() for l in last["output"].splitlines() if l.strip()]
            shown = (said[0][:100] + (" // " + said[-1][:100] if len(said) > 1 else "")) if said else "(no output)"
            result(f"{c['name']} {r['command']} {' '.join(a if len(a) < 40 else a[:37] + '...' for a in r['args'])}".strip(), "ok" if r["ok"] else "FAIL",
                   f"{r['compiler'] or 'no compiler'} | exit {last['exit']} | {shown}")
        result(c["name"], "ok" if row["ok"] else "FAIL", f"{c['package']} {c['version']} | {c['size']} bytes | compilers {row['compilers'] or 'none'}")
    (OUT / "results.json").write_text(json.dumps(rows, indent=1))
    (OUT / "results.txt").write_text("\n".join(lines) + "\n")
    probed = [r for r in rows if r["probed"]]
    bad = [r["name"] for r in probed if not r.get("ok")]
    result("survey", "ok" if not bad else "FAIL", f"{len(probed) - len(bad)} ok, {len(bad)} failed {bad} | not run on arm64")


main()
