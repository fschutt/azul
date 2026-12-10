#!/usr/bin/env python3
"""meta.py meta.json: what `cargo metadata` says about the dependency graph (no build)."""
import collections
import json
import sys

d = json.load(open(sys.argv[1]))
pk = d["packages"]
members = set(d["workspace_members"])
ext = [p for p in pk if p["id"] not in members and p.get("source")]
print("packages: %d total, %d workspace members, %d external (registry/git)" % (len(pk), len(members), len(ext)))

# duplicates
byname = collections.defaultdict(list)
for p in pk:
    byname[p["name"]].append(p["version"])
dups = {n: v for n, v in byname.items() if len(v) > 1}
print("duplicate crate names (more than one version in the lock): %d" % len(dups))
for n, v in sorted(dups.items()):
    print("  dup %s: %s" % (n, ", ".join(sorted(v))))

# who pulls the old copies of the heavy ones
idx = {p["id"]: p for p in pk}
rdeps = collections.defaultdict(list)
for node in d["resolve"]["nodes"]:
    for dep in node["deps"]:
        rdeps[dep["pkg"]].append(node["id"])
for heavy in ("syn", "proc-macro2", "quote", "windows-sys", "windows", "hashbrown", "bitflags", "thiserror", "rand", "getrandom", "toml", "serde_derive", "base64", "itertools", "memchr"):
    ids = [p["id"] for p in pk if p["name"] == heavy]
    if len(ids) > 1:
        for i in ids:
            who = sorted({idx[r]["name"] for r in rdeps[i]})[:6]
            print("  %s %s <- %s" % (heavy, idx[i]["version"], ", ".join(who)))

# proc macros and build scripts among the external crates
pm = [p["name"] for p in ext if any("proc-macro" in t["kind"] for t in p["targets"])]
bs = [p["name"] for p in ext if any("custom-build" in t["kind"] for t in p["targets"])]
print("external proc-macro crates: %d; external crates with a build.rs: %d" % (len(pm), len(bs)))
mpm = [p["name"] for p in pk if p["id"] in members and any("proc-macro" in t["kind"] for t in p["targets"])]
mbs = [p["name"] for p in pk if p["id"] in members and any("custom-build" in t["kind"] for t in p["targets"])]
print("workspace proc-macro crates: %s; workspace build.rs crates: %s" % (mpm, mbs))

# edition and rust-version of the external graph
ed = collections.Counter(p.get("edition", "?") for p in ext)
print("external crates by edition:", dict(ed))
rv = collections.Counter(p.get("rust_version") or "none" for p in ext)
top = sorted(rv.items(), key=lambda kv: (kv[0] == "none", kv[0]))
print("external crates by rust-version:", dict(top))
over = [(p["name"], p["version"], p["rust_version"]) for p in ext if p.get("rust_version") and tuple(int(x) for x in p["rust_version"].split(".")[:2]) >= (1, 92)]
print("external crates that need rust 1.92 or newer: %d" % len(over))
for o in sorted(over, key=lambda o: o[2])[-15:]:
    print("  ", o)

# workspace members: edition, rust-version, publish
m = [p for p in pk if p["id"] in members]
print("members by edition:", dict(collections.Counter(p["edition"] for p in m)))
print("members with rust-version:", sum(1 for p in m if p.get("rust_version")), "of", len(m))
print("members with [lints] table: (see manifests; cargo metadata does not list them)")

# crates by number of direct dependencies (the heaviest manifests)
print("members with the most dependencies:")
for p in sorted(m, key=lambda p: -len(p["dependencies"]))[:8]:
    print("  %3d %s" % (len(p["dependencies"]), p["name"]))

# git and path dependencies outside the workspace
git = [p["name"] + " " + p["version"] for p in pk if p.get("source") and p["source"].startswith("git+")]
print("git dependencies:", git)
