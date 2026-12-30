#!/usr/bin/env python3
"""ingest-go-test.py <work folder>: what ingest.sh does with a program written in Go (a row with "go" in tools.json), with no engine and no network.

The whole of ingest.sh runs, in a copy of its folder, with a fake Wasmer, a fake Go archive (a file: URL) and a small git repository as the source. What is
proven: the Go archive is checked against its sha256; the patches of "go_build" reach the standard library once, before the first build; the build gets the
flags of the row and a fixed environment (GOOS wasip1, no GOFLAGS, GOPRIVATE or token of the machine, no network in the build itself); the provenance names the
commit, the Go release and every patch, the ones of the standard library too, and upload.py takes it; a base commit that is not in the source, a standard
library patch that was changed and a wrong archive stop the row or the run. What is NOT proven: that the real Go builds the programs (a run of ingest.sh does).
Run: python3 -I libs/azci-tools/ingest-go-test.py <work folder>"""
import hashlib, io, json, os, pathlib, shutil, subprocess, sys, tarfile

HERE = pathlib.Path(__file__).resolve().parent
work = pathlib.Path(sys.argv[1]).resolve()
work.mkdir(parents=True, exist_ok=True)
assert not any(work.iterdir()), "the work folder is not empty"
repo = work / "repo"
tools_dir = repo / "libs" / "azci-tools"
tools_dir.mkdir(parents=True)
for name in ("ingest.sh", "pins.sh", "fetch.sh", "engine_pin.py", "upload.py"):
    shutil.copy(HERE / name, tools_dir / name)
(repo / "scripts").mkdir()
shutil.copy(HERE.parents[1] / "scripts" / "check_no_test_hooks.py", repo / "scripts")  # upload.py asks it


def git(folder, *args):
    env = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_SYSTEM=os.devnull)
    who = ["-c", "user.name=t", "-c", "user.email=t@example.org", "-c", "commit.gpgsign=false"]
    return subprocess.run(["git", "-C", str(folder), *who, *args], env=env, capture_output=True, text=True, check=True).stdout.strip()


def patch(name, path, old, new):
    text = f"--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n-{old}\n+{new}\n"
    (tools_dir / name).write_text(text)
    return {"file": f"libs/azci-tools/{name}", "sha384": hashlib.sha384(text.encode()).hexdigest(), "upstream": None, "why": "this test"}


fake_wasmer = work / "fake" / "wasmer"
fake_wasmer.parent.mkdir()
fake_wasmer.write_text('#!/bin/bash\n[ "${1:-}" = "--version" ] && { echo "wasmer 7.6.0"; exit 0; }\ncat "$2"\n')
fake_wasmer.chmod(0o755)


def pinned_engine(path):
    """The row "wasmer" of tools.json that pins this stand-in as the engine of every machine (engine_pin.py checks it)."""
    data = path.read_bytes()
    pin = {"size": len(data), "sha384": hashlib.sha384(data).hexdigest(), "store_version": "7.6.0-test"}
    return {"name": "wasmer", "version": "7.6.0", "get": "no", "engines": {k: pin for k in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin")}}


# the fake go: `build` writes what it was given, and the standard library it saw, to the file after -o
fake_go = b"""#!/bin/bash
echo "$* PROXY=$GOPROXY" >> "$GOROOT/calls"
[ "$1" = build ] || exit 0
while [ "$1" != -o ]; do args="$args $1"; shift; done
{ echo "ARGS$args $3"; echo "STD $(cat "$GOROOT/src/std.go")"; echo "SRC $(cat main.go)"
  echo "ENV $GOOS $GOARCH $GOFLAGS $GOTOOLCHAIN $GOPROXY $GOSUMDB $GOENV $GOWORK cgo=$CGO_ENABLED private=${GOPRIVATE:-} token=${GH_TOKEN:-}${GITHUB_TOKEN:-}"; } > "$2"
"""
archive = work / "go.tar.gz"
with tarfile.open(archive, "w:gz") as tar:
    for name, data, mode in (("go/VERSION", b"go1.25.5\ntime x\n", 0o644), ("go/bin/go", fake_go, 0o755), ("go/src/std.go", b"plain\n", 0o644)):
        info = tarfile.TarInfo(name)
        info.size, info.mode = len(data), mode
        tar.addfile(info, io.BytesIO(data))
source = work / "source"
source.mkdir()
git(source, "init", "-q", "-b", "main")
(source / "main.go").write_text("first\n")
git(source, "add", ".")
git(source, "commit", "-q", "-m", "one")
commit = git(source, "rev-parse", "HEAD")
(source / "main.go").write_text("later\n")
git(source, "commit", "-q", "-am", "two")  # the branch moves on, the row stays at its commit

std, own = patch("std.patch", "src/std.go", "plain", "patched"), patch("own.patch", "main.go", "first", "ours")
sha = hashlib.sha256(archive.read_bytes()).hexdigest()
pins = {"version": "1.25.5", "source_url": "https://go.dev/dl/go1.25.5.src.tar.gz", "patches": [std]}
for key in ("linux_amd64", "linux_aarch64", "darwin_arm64"):
    pins[key + "_url"], pins[key + "_sha256"] = archive.as_uri(), sha


def row(name, at=commit, **more):
    return {"name": name, "version": "1.0.0", "needed_by": "this test", "get": "build", "base": {"repo": source.as_uri(), "ref": "v1.0.0", "commit": at}, **more,
            "go": {"package": "./cmd/x", "flags": ["-ldflags=-s -w"]}, "smoke": {"args": ["--version"], "expect": "STD patched"}}


def ingest(name, go_build, *rows):
    (tools_dir / "tools.json").write_text(json.dumps({"wasmer": {"version": "7.6.0"}, "go_build": go_build, "tools": [pinned_engine(fake_wasmer), *rows]}))
    out = work / name
    env = {k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}
    env.update(WASMER=str(fake_wasmer), AZCI_OUT=str(out), AZCI_WORK=str(work / ("w-" + name)), AZCI_PLATFORM="linux_amd64",
               GOFLAGS="-toolexec=evil", GOPRIVATE="*", GOPROXY="direct", GH_TOKEN="secret", GITHUB_TOKEN="secret")
    (work / ("w-" + name)).mkdir()
    r = subprocess.run(["bash", str(tools_dir / "ingest.sh"), *(t["name"] for t in rows)], capture_output=True, text=True, env=env, cwd=work)
    results = {t["name"]: t for t in json.loads((out / "ingest.json").read_text())["tools"]} if (out / "ingest.json").exists() else {}
    return r, out, results


# 1. two rows, one with a patch of its own: the pinned commit, the flags, the fixed environment, the patched standard library
r, out, got = ingest("good", pins, row("a"), row("b", patches=[own]))
assert r.returncode == 0, r.stdout + r.stderr
a, b = ((out / got[n]["file"]).read_text() for n in "ab")
assert "ARGS build -trimpath -buildvcs=false -ldflags=-s -w ./cmd/x\n" in a and "STD patched\n" in a and "SRC first\n" in a and "SRC ours\n" in b, (a, b)
assert "ENV wasip1 wasm -mod=readonly local off sum.golang.org off off cgo=0 private= token=\n" in a, a
calls = (out / "go" / "go" / "calls").read_text().splitlines()
assert [c.split()[0] + " " + c.split()[1] for c in calls[:2]] == ["mod download", "mod verify"] and len(calls) == 6, calls
assert calls[0].endswith("PROXY=https://proxy.golang.org") and calls[2].endswith("PROXY=off"), calls
overlay = {"repo": pins["source_url"], "ref": "go1.25.5", "commit": None}
assert got["a"]["provenance"] == {"base": {"repo": source.as_uri(), "ref": "v1.0.0", "commit": commit, "overlay": overlay}, "patches": [std]}, got["a"]["provenance"]
assert got["b"]["provenance"]["patches"] == [own, std], got["b"]["provenance"]
proof = {n: {"sha384": "sha384:" + hashlib.sha384((out / got[n]["file"]).read_bytes()).hexdigest(), "proven": True, "cases": {}} for n in "ab"}
(out / "conformance.json").write_text(json.dumps({"all_cases_of_a_tool": True, "tools": proof}))  # upload.py asks for the record of the conformance suite; that one is not the matter here
identity = work / "policy.json"
identity.write_text(json.dumps({"default": "identity", "kinds": {}}))
env = {k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}
env.update(AZCI_POLICY=str(identity), AZCI_TOOLS_JSON=str(tools_dir / "tools.json"))
up = subprocess.run([sys.executable, str(tools_dir / "upload.py"), "--dry-run", str(out)], capture_output=True, text=True, env=env)
assert up.returncode == 0 and "2 objects" in up.stdout + up.stderr, up.stdout + up.stderr
print("ok: the pinned commit is built with the patched standard library and a fixed environment, and the provenance names all of it")

# 2. a commit that the source does not have
r, _, got = ingest("commit", pins, row("a", at="0" * 40))
assert r.returncode == 1 and not got["a"]["ok"] and "error" in got["a"], r.stdout
print("ok: a commit that is not in the source fails the row")

# 3. a patch of the standard library whose bytes are not the ones of tools.json
r, _, got = ingest("patch", dict(pins, patches=[dict(std, sha384="0" * 96)]), row("a"))
assert r.returncode == 1 and "its sha384 is" in got["a"]["error"], r.stdout
print("ok: a changed patch of the standard library fails the row")

# 4. an archive with another sha256 stops the run before anything of it is unpacked
r, out, got = ingest("archive", dict(pins, linux_amd64_sha256="0" * 64), row("a"))
assert r.returncode != 0 and not got and not any((out / "go").iterdir()), r.stdout + r.stderr
print("ok: a Go archive with another sha256 stops the run")
print("ingest-go-test: all passed")
