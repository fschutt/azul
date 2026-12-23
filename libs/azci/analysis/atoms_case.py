"""One case of analysis/atoms_proof.sh: what a job did, in lines that start with ATOMSPROOF.

    python3 -I atoms_case.py <name> <out folder> <wasmer cache folder> <index.json of the store> <wall ms of the command>

It reads <out>/<name>.json (the answer of `azci run --and-wait --json`), <name>.metrics (`azci metrics <job>`), <name>.log (the log of the job)
and <name>.err (what the supervisor said on stderr), and lists the compiled modules in the Wasmer cache: for each file its size and whether
its sha384 is the digest of a compiled module of the store (the engine did not replace it). Every number is read from those files.
"""

import hashlib
import json
import os
import re
import sys

name, out, cache, index_path, wall = sys.argv[1:6]


def read(path):
    try:
        with open(path, encoding="utf-8", errors="replace") as handle:
            return handle.read()
    except OSError:
        return ""


def say(text):
    print(f"ATOMSPROOF case {name} {text}")


answer = read(f"{out}/{name}.json").strip()
try:
    job = json.loads(answer.splitlines()[-1])["jobs"][0]
except (ValueError, KeyError, IndexError):
    say(f"has no answer of the job: {answer[:200]!r}")
    sys.exit(0)
say(f"job {job.get('id')} {job.get('state')} exit {job.get('exit')}: the job {job.get('ms')} ms, the whole command {wall} ms (measured)")

events = {}
for line in read(f"{out}/{name}.metrics").splitlines():
    try:
        record = json.loads(line)
    except ValueError:
        continue
    if "e" in record and "t" in record:
        events.setdefault(record["e"], []).append(record["t"])
phases = []
if "tool_start" in events and "tool_end" in events:
    phases.append(f"tool start {events['tool_end'][-1] - events['tool_start'][0]} ms")
if "start" in events and "end" in events:
    phases.append(f"wasmer {events['end'][-1] - events['start'][0]} ms")
if "queued" in events and "tool_start" in events:
    phases.append(f"queued to tool start {events['tool_start'][0] - events['queued'][0]} ms")
say("phases (events of the job, measured): " + (", ".join(phases) if phases else "none recorded"))

log = read(f"{out}/{name}.log")
guest = re.findall(r"guest-seconds ([0-9.]+)", log)
if guest:
    say(f"the command in the guest: {guest[-1]} s (measured, bash time)")
body = "\n".join(line for line in log.splitlines() if "guest-seconds" not in line and not line.startswith("tools:"))
say(f"output: {len(body.splitlines())} lines, md5 {hashlib.md5(body.encode()).hexdigest()}; first line {body.splitlines()[0][:100] if body else ''!r}")

artifacts = {}
try:
    index = json.load(open(index_path))
    for row in index.get("tables", {}).get("artifacts", {}).get("rows", []):
        artifacts[row.get("digest")] = f"{row.get('compiler')} {row.get('cpu')}"
except (OSError, ValueError):
    pass


def sha384(path):
    digest = hashlib.sha384()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return "sha384:" + digest.hexdigest()


folder = os.path.join(cache, "compiled", "cranelift-opts-unwind644e69365d6edcac-rkyv-v26")
files = sorted(os.listdir(folder)) if os.path.isdir(folder) else []
from_store = 0
for file in files:
    path = os.path.join(folder, file)
    size = os.path.getsize(path)
    made = artifacts.get(sha384(path))
    from_store += made is not None
    say(f"cache {file[:8]} {size} bytes: {'a compiled module of the store (' + made + ')' if made else 'not a module of the store: the engine compiled it'}")
say(f"cache: {len(files)} compiled files, {from_store} of them as the store has them (measured, sha384)")

# the supervisor writes its lines to the log of the job; the command line says its own on stderr
for line in log.splitlines() + read(f"{out}/{name}.err").splitlines():
    if line.startswith("tools:"):
        say(f"says {line[:230]}")
