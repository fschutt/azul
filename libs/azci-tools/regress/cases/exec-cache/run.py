#!/usr/bin/env python3
"""The exec cache (wasmer-bugs/exec-cache.patch): a spawn of a file that was spawned before does not read and hash it again.
exec-cache.c (a WASIX program) spawns /app/child.wasm, a file of PAD_MB with a large custom section, 40 times and prints the median ms of a spawn.
Then it changes the file under the same path in four ways (rewritten in place with the same size and the old mtime put back, rewritten in place,
renamed over, removed and created again) and spawns it after each: the bytes that are on disk must run. The second part is the guard of the key.
Prints MEASURE spawn_ms (the median of the 40) and the lines of the program."""
import os, pathlib, subprocess, sys

case, work, wasmer = pathlib.Path(os.environ["AZCI_CASE"]), pathlib.Path(os.environ["AZCI_WORK"]), os.environ["AZCI_WASMER"]
PAD_MB = int(os.environ.get("AZCI_PAD_MB", "60"))
bugs = case.parents[2] / "wasmer-bugs"


def leb(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def padded(path):
    data = pathlib.Path(path).read_bytes()
    payload = bytes((i * 7) & 0xFF for i in range(4096)) * (PAD_MB * 1024 * 1024 // 4096)
    body = leb(3) + b"pad" + payload
    return data + b"\x00" + leb(len(body)) + body


def run(cmd):
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode:
        print((r.stdout + r.stderr)[-800:])
        sys.exit(1)
    return r


run(["wasixcc", str(bugs / "exec-cache.c"), "-o", str(work / "exec-cache.wasm")])
for tag in ("A", "B"):
    run(["wasixcc", "-DTAG=\"%s\"" % tag, str(bugs / "exec-cache-child.c"), "-o", str(work / ("child-%s.wasm" % tag.lower()))])
    (work / ("child-%s.wasm" % tag.lower())).write_bytes(padded(work / ("child-%s.wasm" % tag.lower())))
sizes = {t: (work / ("child-%s.wasm" % t)).stat().st_size for t in ("a", "b")}
print("NOTE child-a.wasm %d bytes, child-b.wasm %d bytes" % (sizes["a"], sizes["b"]))
r = subprocess.run([wasmer, "run", str(work / "exec-cache.wasm"), "--volume", f"{work}:/app", "--", "40"], capture_output=True, text=True, timeout=900)
print((r.stdout + r.stderr).strip()[-1500:])
import re
m = re.search(r"spawn ms: first ([\d.]+) median ([\d.]+)", r.stdout)
if m:
    print("MEASURE spawn_ms %s" % m.group(2))
    print("MEASURE first_spawn_ms %s" % m.group(1))
sys.exit(r.returncode)
