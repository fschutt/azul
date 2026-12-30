#!/usr/bin/env python3
"""AzCtl (apps/azctl) links the azctl library by path, so its own Cargo.lock holds azctl's whole
dependency tree a second time, and azul's beside it. No gate reads that lock: iso's gates (vendor
checksums, cargo-deny, cargo-vet, the build-script digests, the cooldown) judge iso/Cargo.lock, and
azul's judge the repository's own. They cover AzCtl's copy only while every crate in it is the exact
version one of them judged. This check fails

- on a crate reachable from `azctl` whose version iso's lock does not hold, and
- on any other crate from crates.io whose version neither iso's lock nor azul's holds,

and names it.

With --either the lock is one without azctl (crates/azlin-pay-service): each crate from crates.io in it has to be at a version that
iso's lock or azul's holds.

Usage: root_lock_matches.py [--either] [<AzCtl's Cargo.lock> [<iso's Cargo.lock> [<azul's Cargo.lock>]]]
Fix a finding by moving AzCtl's lock (`cargo update -p <crate>@<old> --precise <version>` in
apps/azctl), never the other way.
"""
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
EITHER = "--either" in sys.argv[1:]
if EITHER:
    sys.argv.remove("--either")
ROOT_LOCK = sys.argv[1] if len(sys.argv) > 1 else os.path.join(HERE, "..", "..", "..", "apps", "azctl", "Cargo.lock")
ISO_LOCK = sys.argv[2] if len(sys.argv) > 2 else os.path.join(HERE, "..", "..", "Cargo.lock")
AZUL_LOCK = sys.argv[3] if len(sys.argv) > 3 else os.path.join(HERE, "..", "..", "..", "Cargo.lock")

# A crate that azctl's tree has in AzCtl and not in iso, each with its reason. It has to be in azul's lock, whose gates judge it.
AZUL_S = {
    "zopfli": "libs/office-core packs office files with it, and cargo builds one `zip` for both",
}
# A version that stays behind azul's, each with its reason. A new version of the crate is a finding again.
HELD = {
    ("sysinfo", "0.40.3"): "0.40.4 wants a newer libc than the exact one of iso; azul's gates judged 0.40.3 before it",
}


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
azul = packages(AZUL_LOCK)
from_registry = {
    (name, version)
    for block in open(ROOT_LOCK).read().split("[[package]]")[1:]
    if re.search(r"^source = ", block, re.M)
    for name in re.findall(r'^name = "([^"]+)"', block, re.M)
    for version in re.findall(r'^version = "([^"]+)"', block, re.M)
}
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


start = [] if EITHER else [k for k in root if k[0] == "azctl"]
if not start and not EITHER:
    print("AzCtl's lock has no azctl: this check reads the wrong file")
    sys.exit(1)
seen = set()
todo = list(start)
while todo:
    k = todo.pop()
    if k in seen:
        continue
    seen.add(k)
    todo.extend(resolve(e) for e in root.get(k, []))

missing = sorted(k for k in seen if k not in iso and not (k[0] in AZUL_S and k in azul))
unjudged = sorted(k for k in from_registry if k not in seen and k not in iso and k not in azul and k not in HELD)
if EITHER:
    print("crates in %s: %d" % (ROOT_LOCK, len(root)))
else:
    print("crates in AzCtl's lock: %d, reachable from azctl: %d" % (len(root), len(seen)))
for name, version in missing:
    held = sorted(v for (n, v) in iso if n == name)
    print("NOT AT ISO'S VERSION %s %s (iso: %s)" % (name, version, ", ".join(held) or "none"))
for name, version in unjudged:
    held = sorted(v for (n, v) in azul if n == name)
    print("NO GATE JUDGES %s %s (azul: %s)" % (name, version, ", ".join(held) or "none"))
sys.exit(1 if missing or unjudged else 0)
