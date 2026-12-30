#!/usr/bin/env python3
"""ingest-env-test.py <work folder>: what a build of ingest.sh sees of the machine, which engine it takes, and how it ends a build that hangs. No network.

The whole of ingest.sh runs in a copy of its folder, with a stand-in engine and with "builds" that are a few lines of bash on a local git repository.
Run: python3 -I libs/azci-tools/ingest-env-test.py <work folder>"""
import hashlib, json, os, pathlib, re, shutil, subprocess, sys, time

HERE = pathlib.Path(__file__).resolve().parent
work = pathlib.Path(sys.argv[1]).resolve()
work.mkdir(parents=True, exist_ok=True)
assert not any(work.iterdir()), "the work folder is not empty"
tools_dir = work / "repo" / "libs" / "azci-tools"
tools_dir.mkdir(parents=True)
for name in ("ingest.sh", "pins.sh", "fetch.sh", "engine_pin.py", "upload.py"):
    shutil.copy(HERE / name, tools_dir / name)
(work / "repo" / "scripts").mkdir()
shutil.copy(HERE.parents[1] / "scripts" / "check_no_test_hooks.py", work / "repo" / "scripts")  # upload.py asks it


def script(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(0o755)
    return path


VERSION = '#!/bin/bash\n[ "${1:-}" = "--version" ] && { echo "wasmer 7.6.0"; exit 0; }\n'
engine = script(work / "engine" / "wasmer-7.6.0-x86_64-unknown-linux-gnu", VERSION + 'echo "PINNED ENGINE"\n')
other = script(work / "other" / "wasmer", VERSION + 'echo "OTHER ENGINE"\n')
data = engine.read_bytes()
pin = {"size": len(data), "sha384": hashlib.sha384(data).hexdigest(), "store_version": "7.6.0-test"}
ENGINE_ROW = {"name": "wasmer", "version": "7.6.0", "get": "no", "engines": {k: pin for k in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin")}}

source = work / "source"
source.mkdir()
git = lambda *a: subprocess.run(["git", "-C", str(source), "-c", "user.name=t", "-c", "user.email=t@example.invalid", *a], capture_output=True, text=True, check=True).stdout.strip()
git("init", "-q", "-b", "main")
(source / "x").write_text("x\n")
git("add", "x")
git("commit", "-q", "-m", "one")
git("tag", "v1")
BASE = {"repo": source.as_uri(), "ref": "v1", "commit": git("rev-parse", "HEAD")}
rustc = script(work / "bin" / "rustc", '#!/bin/bash\necho "host: x86_64-unknown-linux-gnu"\n')
smoke = script(tools_dir / "smoke.sh", '#!/bin/bash\necho "SMOKE OK"\n')
(work / "package.webc").write_bytes(b"a package")
PACKAGE = {"name": "package", "version": "1", "needed_by": "this test", "get": "package", "package": "azci/package", "url": (work / "package.webc").as_uri(),
           "sha256": hashlib.sha256(b"a package").hexdigest(), "smoke": {"entrypoint": "x", "args": [], "expect": "ENGINE"}}


def native(name, *lines):
    return {"name": name, "version": "1", "needed_by": "this test", "get": "build", "base": BASE, "build": list(lines), "binary": "made", "smoke": {"script": "smoke.sh", "expect": "SMOKE OK"}}


def ingest(name, rows, **more):
    (tools_dir / "tools.json").write_text(json.dumps({"wasmer": {"version": "7.6.0"}, "tools": [ENGINE_ROW, *rows]}))
    out = work / name
    env = {"PATH": f"{rustc.parent}:{os.environ['PATH']}", "HOME": str(work / "home"), "AZCI_OUT": str(out), "TMPDIR": str(work), **more}
    (work / "home").mkdir(exist_ok=True)
    r = subprocess.run(["bash", str(tools_dir / "ingest.sh"), *(t["name"] for t in rows)], capture_output=True, text=True, env=env, cwd=work)
    got = json.loads((out / "ingest.json").read_text()) if (out / "ingest.json").exists() else None
    return r, out, got


# 0. a variable that ingest.sh or its helpers read from the person who starts it is in the list KEPT: `AZCI_JOBS=3 bash ingest.sh` reaches a build only that way
texts = [(HERE / name).read_text() for name in ("ingest.sh", "pins.sh", "fetch.sh", "pin_wasixcc.sh", "engine_pin.py")]
kept = set(re.search(r'^KEPT="([^"]*)"', texts[0], re.M).group(1).split())
code = "\n".join(re.sub(r"(^|\s)#.*", "", line) for text in texts for line in text.splitlines())
read = set(re.findall(r"\$\{(AZCI_[A-Z0-9_]+):[-=?+]", code)) | set(re.findall(r'environ(?:\.get\(|\[)"(AZCI_[A-Z0-9_]+)"', code))
own = set(re.findall(r"\b(AZCI_[A-Z0-9_]+)=", code))  # set by the scripts themselves, for the parts that they start
assert read - own <= kept, f"add to KEPT in ingest.sh: {sorted(read - own - kept)}"
assert len(read) > 8, read
print("ok: every variable that the scripts read is in the list")

# 1. the variables of the machine do not reach a build, and the token is in no environment of its parents either
MACHINE = {"CFLAGS": "-march=native", "CXXFLAGS": "-O1", "LDFLAGS": "-L/x", "MAKEFLAGS": "-j99", "RUSTFLAGS": "-Ctarget-cpu=native", "CPATH": "/x", "LD_LIBRARY_PATH": "/x",
           "BASH_ENV": "/dev/null", "GITHUB_TOKEN": "secret-github-1", "GH_TOKEN": "secret-github-2", "AWS_SECRET_ACCESS_KEY": "secret-aws", "GITHUB_ENV": "/x", "LANG": "de_DE.UTF-8",
           "AZCI_JOBS": "3"}
parents = 'p=$$; while [ "$p" -gt 1 ] && [ -r /proc/$p/environ ]; do tr "\\0" "\\n" < /proc/$p/environ; grep -qz clean-env /proc/$p/cmdline && break; p=$(ps -o ppid= -p $p | tr -d " "); done'
r, out, got = ingest("env", [native("env", 'mkdir -p "$CARGO_TARGET_DIR"', 'env > "$CARGO_TARGET_DIR/made"', parents + ' > "$CARGO_TARGET_DIR/parents"')], **MACHINE)
assert r.returncode == 0, r.stdout + r.stderr
seen = dict(line.split("=", 1) for line in (out / got["tools"][0]["file"]).read_text().splitlines() if "=" in line)
assert not set(MACHINE) - {"AZCI_JOBS"} & set(seen), sorted(set(MACHINE) & set(seen))
assert seen["AZCI_JOBS"] == "3" and seen["LC_ALL"] == "C" and seen["TZ"] == "UTC" and seen["HOME"] == str(work / "home"), seen
known = {"PATH", "HOME", "TMPDIR", "AZCI_OUT", "AZCI_JOBS", "LC_ALL", "TZ", "GIT_TERMINAL_PROMPT", "PWD", "OLDPWD", "SHLVL", "_", "WASMER", "OUT", "HERE", "REPO", "AZCI_HOST", "CARGO_TARGET_DIR", "AZCI_TOOLS"}
assert set(seen) <= known | {"__CF_USER_TEXT_ENCODING", "LC_CTYPE"}, sorted(set(seen) - known)
if sys.platform == "linux":
    text = (work / "repo" / "target" / "azci-env" / "parents").read_text()
    assert "LC_ALL=C" in text and "secret" not in text, "a parent of the build holds a token"
assert "secret" not in r.stdout + r.stderr
print("ok: a build sees the variables of the list and no flag, token or language of the machine")

# 2. the engine: the pinned file is taken, another one is refused, a trial says so and cannot be uploaded; a wasmer in the PATH is not used
r, out, got = ingest("pinned", [PACKAGE], WASMER=str(engine))
assert r.returncode == 0 and got["engine"]["engine"] == "pinned" and got["engine"]["version"] == "7.6.0-test", r.stdout + r.stderr
r, _, got = ingest("other", [PACKAGE], WASMER=str(other))
assert r.returncode == 2 and got is None and "is not the pinned engine" in r.stderr, (r.returncode, r.stderr)
r, out, got = ingest("trial", [PACKAGE], WASMER=str(other), AZCI_ENGINE_TRIAL="1")
assert r.returncode == 0 and got["engine"]["engine"] == "trial", r.stdout + r.stderr
up = subprocess.run([sys.executable, str(tools_dir / "upload.py"), "--dry-run", str(out)], capture_output=True, text=True,
                    env={"PATH": os.environ["PATH"], "HOME": str(work / "home"), "AZCI_TOOLS_JSON": str(tools_dir / "tools.json")})
assert up.returncode != 0 and "trial engine" in up.stderr, up.stdout + up.stderr
(work / "path" / "engine").mkdir(parents=True)
shutil.copy(engine, work / "path" / "engine" / "wasmer-engine")  # what an earlier run loaded from the store
r, _, got = ingest("path", [PACKAGE], PATH=f"{other.parent}:{os.environ['PATH']}")
assert r.returncode == 0 and got["engine"]["path"] == str((work / "path" / "engine" / "wasmer-engine").resolve()), r.stdout + r.stderr
print("ok: the engine is the pinned one; another one is refused, or a trial that upload.py does not send")

# 3. a build that hangs is stopped with the processes that it started, and a program that writes much to stderr first does not hang
t = native("hangs", f'sleep 600 & echo $! > "{work}/pid"; wait')
text = (tools_dir / "ingest.sh").read_text()
assert text.count("cwd=src, env=env, timeout=3600)") >= 1
(tools_dir / "ingest.sh").write_text(text.replace("cwd=src, env=env, timeout=3600)", "cwd=src, env=env, timeout=3)"))
begun = time.time()
r, _, got = ingest("hangs", [t])
assert r.returncode == 1 and "no end after 3 s" in got["tools"][0]["error"] and time.time() - begun < 60, (r.returncode, got)
pid = int((work / "pid").read_text())
for _ in range(50):
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
    if not state or state.startswith("Z"):
        break
    time.sleep(0.1)
else:
    raise AssertionError(f"the process {pid} of the build still runs ({state})")
r, _, got = ingest("much", [native("much", "head -c 20000000 /dev/zero >&2", 'mkdir -p "$CARGO_TARGET_DIR"; echo x > "$CARGO_TARGET_DIR/made"')])
assert r.returncode == 0, r.stdout[-2000:] + r.stderr[-2000:]
print("ok: a build that hangs is stopped with its processes, and 20 MB on stderr are read")
print("ingest-env-test: all passed")
