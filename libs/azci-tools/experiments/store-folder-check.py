#!/usr/bin/env python3
"""store-folder-check.py <azci binary> <folder>: read a tool store that is a folder back with azci, the reader of a node.

The folder is what `upload.py --folder` wrote: index.json and blobs/sha384-<hex>. This script asks four things.
  1. Does every row have its blob, with the stored size of the row? An identity blob hashes to its digest. A zstd blob is unpacked with the
     program zstd and then hashes to its digest and has the plain size of the row. (An azc1 blob has no decoder but azci.)
  2. Does `azci tool replicate --from <folder> --to <database>` copy the whole store, and do the rows of the copy carry the digests and sizes of
     the index? This is the reader of azci decoding every blob: it stops on a blob that does not unpack to its digest.
  3. How long does the reader take for each tool? One `azci tool replicate --from <folder> --to <new folder> <name>` each: it reads the blob,
     unpacks it to check the digest and keeps the stored stream. (Decode and check, no database. Not the time of a node that unpacks to a file.)
  4. Does `AZCI_TOOLS=<folder> azci tool ls` list every tool, and does `AZCI_TOOLS=<folder> azci setup` put the Wasmer of the folder in place?
One RESULT line each. The exit status is 1 when any check failed. Nothing leaves the machine: no store address, no secret.
"""
import hashlib
import json
import os
import pathlib
import sqlite3
import subprocess
import sys
import time

CHUNK = 1 << 24


def run(cmd, env, extra=None):
    """The seconds a command took and its result. The environment has no AZCI_ variable but the ones in `extra`."""
    env = dict(env)
    env.update(extra or {})
    t = time.perf_counter()
    done = subprocess.run(cmd, capture_output=True, text=True, env=env)
    return time.perf_counter() - t, done


def sha384_of(path):
    h = hashlib.sha384()
    with open(path, "rb") as f:
        while True:
            data = f.read(CHUNK)
            if not data:
                return h.hexdigest()
            h.update(data)


def unpacked_zstd(path):
    """sha384 and length of what `zstd -d` makes of a file."""
    h, n = hashlib.sha384(), 0
    with subprocess.Popen(["zstd", "-d", "--long=27", "-q", "-c", str(path)], stdout=subprocess.PIPE) as p:
        while True:
            data = p.stdout.read(CHUNK)
            if not data:
                break
            h.update(data)
            n += len(data)
        if p.wait() != 0:
            return None, n
    return h.hexdigest(), n


def tail(text, n=2):
    return " / ".join(line.strip() for line in text.strip().splitlines()[-n:])[:300]


def main():
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    azci = str(pathlib.Path(sys.argv[1]).resolve())
    folder = pathlib.Path(sys.argv[2]).resolve()
    index = json.loads((folder / "index.json").read_text())
    tools, artifacts = index["tools"], index["tables"]["artifacts"]["rows"]
    env = {k: v for k, v in os.environ.items() if not k.startswith("AZCI_") and k not in ("GH_TOKEN", "GITHUB_TOKEN")}
    work = pathlib.Path(os.environ.get("RUNNER_TEMP") or os.getcwd()) / "azci-folder-check"
    work.mkdir(parents=True, exist_ok=True)
    failed = 0

    def say(ok, text):
        nonlocal failed
        failed += 0 if ok else 1
        print("RESULT | folder | %s | %s" % ("ok" if ok else "FAILED", text), flush=True)

    print("RESULT | folder | %d tools, %d artifacts, %d files in blobs/" % (len(tools), len(artifacts), len(list((folder / "blobs").iterdir()))))

    # 1. the blobs
    objects = {}
    for table, rows in (("tools", tools), ("artifacts", artifacts)):
        for r in rows:
            objects[r["digest"]] = (r["encoding"], r["size"], r["stored_size"])
    zstd_checked = azc1 = identity = bad = 0
    for digest, (encoding, size, stored) in sorted(objects.items()):
        blob = folder / "blobs" / ("sha384-" + digest[7:])
        if not blob.is_file() or blob.stat().st_size != stored:
            say(False, "blob of %s: missing or not %d bytes" % (digest[:19], stored))
            bad += 1
        elif encoding == "identity":
            identity += 1
            if sha384_of(blob) != digest[7:]:
                say(False, "blob of %s: identity bytes do not hash to the digest" % digest[:19])
                bad += 1
        elif encoding == "zstd":
            zstd_checked += 1
            found, n = unpacked_zstd(blob)
            if found != digest[7:] or n != size:
                say(False, "blob of %s: zstd unpacks to another digest or length" % digest[:19])
                bad += 1
        else:
            azc1 += 1
    if not bad:
        say(True, "every object has its blob: %d identity (hash checked), %d zstd (unpacked with zstd, digest and length checked), %d azc1 (azci only)" % (identity, zstd_checked, azc1))

    # 2. the whole store through the reader of azci
    copy = work / "copy.db"
    seconds, done = run([azci, "tool", "replicate", "--from", str(folder), "--to", str(copy)], env)
    if done.returncode != 0:
        say(False, "azci tool replicate of the whole folder: exit %d, %s" % (done.returncode, tail(done.stderr or done.stdout)))
    else:
        try:
            db = sqlite3.connect(str(copy))
            got_tools = {(n, v, t, d, s) for n, v, t, d, s in db.execute("SELECT name, version, target, digest, size FROM tools")}
            got_art = {(m, e, p, c, st, tg, cpu, d, s) for m, e, p, c, st, tg, cpu, d, s in db.execute(
                "SELECT module, engine, patch_set, compiler, settings, target, cpu, digest, size FROM artifacts")}
            want_tools = {(r["name"], r["version"], r["target"], r["digest"], r["size"]) for r in tools}
            want_art = {(r["module"], r["engine"], r["patch_set"], r["compiler"], r["settings"], r["target"], r["cpu"], r["digest"], r["size"]) for r in artifacts}
            same = got_tools == want_tools and got_art == want_art
            say(same, "azci tool replicate of the whole folder: %.1f s, exit 0, the copy has %d of %d tools and %d of %d artifacts, digests and sizes %s" % (
                seconds, len(got_tools & want_tools), len(want_tools), len(got_art & want_art), len(want_art), "equal" if same else "DIFFERENT"))
        except sqlite3.Error as e:
            say(False, "azci tool replicate of the whole folder: exit 0 but the copy cannot be read: %s" % e)

    # 3. the time of the reader for each tool
    for r in sorted(tools, key=lambda r: -r["size"]):
        target = work / ("one-" + r["name"] + "-" + r["target"])
        target.mkdir(parents=True, exist_ok=True)
        seconds, done = run([azci, "tool", "replicate", "--from", str(folder), "--to", str(target), r["name"]], env)
        if done.returncode != 0:
            say(False, "read %s %s: exit %d, %s" % (r["name"], r["target"], done.returncode, tail(done.stderr or done.stdout)))
            continue
        print("RESULT | read | %-14s | %-26s | %-8s | plain %11d | stored %11d | %6.2f s | %7.1f MB/s plain" % (
            r["name"], r["target"], r["encoding"], r["size"], r["stored_size"], seconds, r["size"] / 1e6 / max(seconds, 1e-9)), flush=True)

    # 4. the folder as the store of a node
    own = {"AZCI_TOOLS": str(folder)}
    seconds, done = run([azci, "tool", "ls"], env, own)
    listed = done.stdout + done.stderr
    missing = [r["name"] for r in tools if r["name"] not in listed]
    say(done.returncode == 0 and not missing, "AZCI_TOOLS=<folder> azci tool ls: exit %d, %d lines, %s" % (
        done.returncode, len(listed.strip().splitlines()), "every tool is listed" if not missing else "not listed: " + " ".join(missing)))
    machine = subprocess.run(["uname", "-m"], capture_output=True, text=True).stdout.strip()
    home = work / "home-setup"
    home.mkdir(exist_ok=True)
    seconds, done = run([azci, "setup"], env, {**own, "HOME": str(home)})
    say(done.returncode == 0, "AZCI_TOOLS=<folder> azci setup (%s): %.1f s, exit %d, %s" % (machine, seconds, done.returncode, tail(done.stdout + done.stderr, 1)))
    print("RESULT | folder | %s" % ("all checks passed" if not failed else "%d check(s) FAILED" % failed))
    return 1 if failed else 0


sys.exit(main())
