#!/usr/bin/env python3
"""ingest-publisher-test.py <work folder>: what ingest.sh does with a package of a third party (a row with "publisher" in tools.json), with no engine and no network.

The whole of ingest.sh runs, in a copy of its folder, with a fake Wasmer and two fake packages (a file: URL each). Fake `sudo` and `unshare` stand for the ones of a
runner. What is proven: the publisher block goes into the provenance of its row and of no other; the smoke test of that row runs through
`sudo -n unshare -n -- env WASMER_DIR=... ` with a Wasmer folder of its own, and ingest.json says "offline": true; the smoke test of a row without a publisher
runs as before and has no "offline"; where the namespace is not possible (AZCI_NETLESS=0) the result says "offline": false; and upload.py takes the first
ingest and refuses the second. What is NOT proven: that a real `unshare -n` takes the network away (that needs a runner: the survey, run 49366796285, did it).
Run: python3 -I libs/azci-tools/ingest-publisher-test.py <work folder>"""
import hashlib, json, os, pathlib, shutil, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent
work = pathlib.Path(sys.argv[1]).resolve()
work.mkdir(parents=True, exist_ok=True)
assert not any(work.iterdir()), "the work folder is not empty"
tools_dir = work / "repo" / "libs" / "azci-tools"
tools_dir.mkdir(parents=True)
for name in ("ingest.sh", "pins.sh", "fetch.sh", "engine_pin.py"):
    shutil.copy(HERE / name, tools_dir / name)


def script(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    path.chmod(0o755)


script(work / "fake" / "wasmer", """#!/bin/bash
if [ "${1:-}" = "--version" ]; then echo "wasmer 7.6.0"; exit 0; fi
{ echo "run $*"; echo "WASMER_DIR=${WASMER_DIR:-}"; } >> "$AZCI_OUT/fake.log"
echo "PUB OK"
""")
script(work / "netless" / "sudo", """#!/bin/bash
[ "${1:-}" = "-n" ] && shift
exec "$@"
""")
script(work / "netless" / "unshare", """#!/bin/bash
echo "unshare $*" >> "$AZCI_OUT/fake.log"
[ "${1:-}" = "-n" ] && shift
[ "${1:-}" = "--" ] && shift
exec "$@"
""")
pub_bytes, plain_bytes = b"a package of a third party " * 100, b"a package of the registry owner " * 100
(work / "pub.webc").write_bytes(pub_bytes)
(work / "plain.webc").write_bytes(plain_bytes)
PUBLISHER = {"name": "icedcoffee", "registry": "https://wasmer.io/icedcoffee/make@4.4.2", "released": "2026-11-04", "license": "GPL-3.0-or-later",
             "upstream_version": "4.4.1", "upstream_version_from": "package description", "source_url": "https://ftp.gnu.org/gnu/make/make-4.4.1.tar.gz",
             "source_sha256": "dd16fb1d67bfab79a72f5e8390735c49e3e8e70b4945a15ab1f81ddb78658fb3"}
smoke = {"entrypoint": "x", "args": ["--version"], "expect": "PUB OK"}
def pinned_engine(path):
    """The row "wasmer" of tools.json that pins this stand-in as the engine of every machine (engine_pin.py checks it)."""
    data = path.read_bytes()
    pin = {"size": len(data), "sha384": hashlib.sha384(data).hexdigest(), "store_version": "7.6.0-test"}
    return {"name": "wasmer", "version": "7.6.0", "get": "no", "engines": {k: pin for k in ("x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "aarch64-apple-darwin")}}


spec = {"wasmer": {"version": "7.6.0"}, "tools": [
    pinned_engine(work / "fake" / "wasmer"),
    {"name": "pub", "version": "1.0.0", "needed_by": "this test", "get": "package", "package": "icedcoffee/pub", "url": (work / "pub.webc").as_uri(),
     "sha256": hashlib.sha256(pub_bytes).hexdigest(), "publisher": PUBLISHER, "smoke": smoke},
    {"name": "plain", "version": "2.0.0", "needed_by": "this test", "get": "package", "package": "wasmer/plain", "url": (work / "plain.webc").as_uri(),
     "sha256": hashlib.sha256(plain_bytes).hexdigest(), "smoke": smoke},
]}
(tools_dir / "tools.json").write_text(json.dumps(spec))
identity = work / "policy-identity.json"
identity.write_text(json.dumps({"default": "identity", "kinds": {}}))


def ingest(name, env_extra):
    out = work / name
    env = {k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}
    env.update(WASMER=str(work / "fake" / "wasmer"), AZCI_OUT=str(out), **env_extra)
    (out).mkdir(parents=True)
    r = subprocess.run(["bash", str(tools_dir / "ingest.sh"), "pub", "plain"], capture_output=True, text=True, env=env, cwd=work)
    assert r.returncode == 0, f"ingest.sh exit {r.returncode}\n{r.stdout}\n{r.stderr}"
    tools = {t["name"]: t for t in json.loads((out / "ingest.json").read_text())["tools"]}
    log = (out / "fake.log").read_text().splitlines()
    return out, tools, log


def dry_run(out):
    env = {k: v for k, v in os.environ.items() if not k.startswith("AZCI_")}
    env.update(AZCI_POLICY=str(identity), AZCI_TOOLS_JSON=str(tools_dir / "tools.json"))
    r = subprocess.run([sys.executable, str(HERE / "upload.py"), "--dry-run", str(out)], capture_output=True, text=True, env=env)
    return r.returncode, r.stdout + r.stderr


# 1. the machine cannot take the network away: the smoke test runs, the result says so
out1, t1, log1 = ingest("without-namespace", {"AZCI_NETLESS": "0"})
assert t1["pub"]["ok"] and t1["plain"]["ok"], t1
assert t1["pub"]["offline"] is False, t1["pub"]
assert "offline" not in t1["plain"], "a row without a publisher has no offline result"
assert t1["pub"]["provenance"] == {"base": {"repo": (work / "pub.webc").as_uri(), "ref": "1.0.0", "commit": None}, "patches": [], "publisher": PUBLISHER}, t1["pub"]["provenance"]
assert set(t1["plain"]["provenance"]) == {"base", "patches"}, t1["plain"]["provenance"]
assert not any(line.startswith("unshare") for line in log1), log1
code, said = dry_run(out1)
assert code != 0 and "pub 1.0.0" in said and "without network" in said and "Nothing was uploaded" in said, (code, said)
print("ok: without a network namespace the result says offline false, only the publisher row carries the block, and upload.py refuses it")

# 2. the machine can: the smoke test of the publisher row runs through sudo and unshare, with a Wasmer folder of its own
path = f"{work / 'netless'}{os.pathsep}{os.environ['PATH']}"
out2, t2, log2 = ingest("with-namespace", {"PATH": path})
assert t2["pub"]["ok"] and t2["pub"]["offline"] is True, t2["pub"]
assert "offline" not in t2["plain"], t2["plain"]
calls = [line for line in log2 if line.startswith("unshare")]
assert len(calls) == 2 and calls[0] == "unshare -n true" and calls[1].startswith("unshare -n -- env WASMER_DIR=") and "azci-netless-" in calls[1], calls
assert "WASMER_CACHE_DIR=" in calls[1] and "HOME=" in calls[1] and "PATH=" in calls[1], calls[1]
dirs = [line for line in log2 if line.startswith("WASMER_DIR=")]
assert len(dirs) == 2 and "azci-netless-" in dirs[0] and "azci-netless-" not in dirs[1], dirs
proof = {t["name"]: {"sha384": "sha384:" + hashlib.sha384((out2 / t["file"]).read_bytes()).hexdigest(), "proven": True, "cases": {}} for t in t2.values()}
(out2 / "conformance.json").write_text(json.dumps({"all_cases_of_a_tool": True, "tools": proof}))  # the record of the conformance suite is not the matter here
code, said = dry_run(out2)
assert code == 0 and "2 objects" in said, (code, said)
print("ok: with a namespace the publisher row runs through sudo -n unshare -n, offline is true, the other row runs as before, and upload.py takes it")

# 3. the probe is asked once, whatever the number of rows
assert sum(1 for line in log2 if line == "unshare -n true") == 1, log2
print("ingest-publisher-test: all passed")
