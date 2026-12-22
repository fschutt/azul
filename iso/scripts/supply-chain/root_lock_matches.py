#!/usr/bin/env python3
"""The AzCtl GUI (apps/azctl) links the azctl library by path, so the apps workspace's own
Cargo.lock (the repository root's) holds azctl's whole dependency tree a second time. iso's gates
(vendor checksums, cargo-deny, cargo-vet, the build-script digests, the cooldown) judge
iso/Cargo.lock only. They cover the root lock's copy of the tree only while every crate in it is
the exact version iso's lock has: this check fails on any crate reachable from `azctl` in the
root lock whose version iso's lock does not hold, and names it.

Usage: root_lock_matches.py [<root Cargo.lock> [<iso Cargo.lock>]]
Fix a finding by moving the root lock to iso's version (`cargo update -p <crate>@<old>
--precise <iso's>` in the repository root), never the other way.
"""
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT_LOCK = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "..", "..", "..", "Cargo.lock")
ISO_LOCK = sys.argv[2] if len(sys.argv) > 2 else os.path.join(HERE, "..", "..", "Cargo.lock")


def packages(path):
    """(name, version) -> its dependency entries ("name" or "name version")."""
    out = {}
    for block in open(path).read().split("[[package]]")[1:]:
        name = re.search(r'^name = "([^"]+)"', block, re.M).group(1)
        version = re.search(r'^version = "([^"]+)"', block, re.M).group(1)
        deps = re.search(r"^dependencies = \[(.*?)\]", block, re.M | re.S)
        entries = re.findall(r'"([^"]+)"', deps.group(1)) if deps else []
        out[(name, version)] = entries
    return out


root = packages(ROOT_LOCK)
iso = packages(ISO_LOCK)
by_name = {}
for name, version in root:
    by_name.setdefault(name, []).append(version)


def resolve(entry):
    """A dependency entry of the root lock as its (name, version)."""
    parts = entry.split(" ")
    name = parts[0]
    if len(parts) > 1:
        return (name, parts[1])
    versions = by_name.get(name, [])
    if len(versions) != 1:
        raise SystemExit("root lock: %s is ambiguous (%s)" % (entry, versions))
    return (name, versions[0])


start = [k for k in root if k[0] == "azctl"]
if not start:
    print("the root lock has no azctl: nothing links it")
    sys.exit(0)
seen = set()
todo = list(start)
while todo:
    k = todo.pop()
    if k in seen:
        continue
    seen.add(k)
    todo.extend(resolve(e) for e in root.get(k, []))

missing = sorted(k for k in seen if k not in iso)
print("crates reachable from azctl in the root lock: %d" % len(seen))
for name, version in missing:
    held = sorted(v for (n, v) in iso if n == name)
    print("NOT AT ISO'S VERSION %s %s (iso: %s)" % (name, version, ", ".join(held) or "none"))
sys.exit(1 if missing else 0)
