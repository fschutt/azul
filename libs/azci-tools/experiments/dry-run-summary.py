#!/usr/bin/env python3
"""dry-run-summary.py [azci-out]: the list of a dry run as lines for a person: what the run was, the totals, every tool with its version, target, sizes, encoding and
full sha384, the artifacts by target and CPU with their digests, what is excluded and what is re-keyed. It reads dry-run-meta.json, dry-run-list.json, excluded.json and
rekeyed.json of the folder that `store-publish.sh fetch-dry-run` makes (default <repo>/azci-out). It changes nothing and contacts nothing."""
import collections
import json
import pathlib
import sys

out = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else pathlib.Path(__file__).resolve().parents[3] / "azci-out")


def load(name, default):
    path = out / name
    return json.loads(path.read_text()) if path.is_file() else default


meta = load("dry-run-meta.json", {})
listing = load("dry-run-list.json", {"objects": []})
objects = listing["objects"]
tools = sorted((o for o in objects if o["key"][0] == "tools"), key=lambda o: (o["key"][1], o["key"][3]))
arts = [o for o in objects if o["key"][0] == "artifacts"]
print(f"dry run {meta.get('run_id')}: commit {meta.get('sha')}, ref {meta.get('ref')}, made {meta.get('created')}")
print(f"inputs: artifact_run {meta.get('artifact_run')!r}, ingest_runs {meta.get('ingest_runs')!r}")
for f, blob in sorted((meta.get("inputs") or {}).items()):
    print(f"  deciding file {f} {blob}")
different = {o["digest"] for o in objects}
print(f"list: {len(objects)} objects ({len(tools)} tools, {len(arts)} artifacts), {len(different)} different digests; plain {listing.get('plain_bytes')} bytes, "
      f"stored {listing.get('stored_bytes')} bytes ({100 * listing.get('stored_bytes', 0) / max(listing.get('plain_bytes', 1), 1):.1f} percent)")
print("\nTOOLS (name, version, target, plain, stored, encoding, sha384 of the plain bytes)")
for o in tools:
    _, name, version, target = o["key"]
    print(f"  {name} {version} {target} {o['size']} {o['stored']} {o['encoding']} {o['digest']}")
groups = collections.Counter((o["target"], o["key"][7]) for o in arts)
print("\nARTIFACTS by target and CPU: " + ", ".join(f"{t} {c}: {n}" for (t, c), n in sorted(groups.items())))
for o in sorted(arts, key=lambda o: (o["target"], o["key"][7], o["key"][1])):
    print(f"  {o['label']} {o['size']} {o['stored']} {o['encoding']} {o['digest']}")
excluded = load("excluded.json", {"excluded": []})["excluded"]
print(f"\nEXCLUDED: {len(excluded)} artifacts")
for r in sorted({e["reason"] for e in excluded}):
    group = [e for e in excluded if e["reason"] == r]
    print(f"  {len(group)} ({', '.join(sorted({e['cpu'] + ' ' + e['compiler'] for e in group}))}): {r}")
rekeyed = load("rekeyed.json", {"rekeyed": []})["rekeyed"]
print(f"\nRE-KEYED: {len(rekeyed)} artifacts ({', '.join(sorted({r['target'] for r in rekeyed}))})")
for r in sorted({(d["target"], d["measured"]) for d in rekeyed}):
    group = [d for d in rekeyed if (d["target"], d["measured"]) == r]
    names = set(group[0]["measured_names"])
    print(f"  {r[0]}: {len(group)} artifacts, compared {sum(d['name'] in names for d in group)}: {r[1]}")
