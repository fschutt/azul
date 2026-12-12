#!/usr/bin/env python3
"""Crates of crates.io that the compiler build needs in a changed form for the WASIX target (our own changes, written against the
published sources of each crate, which are MIT or Apache-2.0).
usage: python3 -I crates.py <rust tree>
Each crate is fetched from static.crates.io at the version and the checksum of the Cargo.lock of the rust tree, changed by an exact
text replacement (it must match once), put under src/tools/wasix-crates and used through [patch.crates-io] of the root Cargo.toml.
  getrandom 0.3.3 and 0.4.2: the backend for WASI is chosen by target_env = "p1" (or "p2"); the target of WASIX has the env "dl".
  Its imports are those of preview 1 (random_get), so it takes the p1 backend."""
import hashlib
import io
import pathlib
import re
import sys
import tarfile
import urllib.request

tree = pathlib.Path(sys.argv[1])
LOCK = (tree / "Cargo.lock").read_text()
OLD = '            if #[cfg(target_env = "p1")] {\n                mod wasi_p1;'
NEW = '            if #[cfg(any(target_env = "p1", target_env = "dl"))] {\n                mod wasi_p1;'
CRATES = [
    ("getrandom", "0.3.3", [("src/backends.rs", OLD, NEW)]),
    ("getrandom", "0.4.2", [("src/backends.rs", OLD, NEW)]),
]
dest_root = tree / "src/tools/wasix-crates"
entries = []
for name, ver, edits in CRATES:
    m = re.search(r'name = "%s"\nversion = "%s"\nsource = "[^"]+"\nchecksum = "([0-9a-f]+)"' % (re.escape(name), re.escape(ver)), LOCK)
    if not m:
        sys.exit(f"{name} {ver} is not in Cargo.lock any more")
    want = m.group(1)
    d = dest_root / f"{name}-{ver}"
    if not d.exists():
        url = f"https://static.crates.io/crates/{name}/{name}-{ver}.crate"
        req = urllib.request.Request(url, headers={"User-Agent": "azci-ingest"})
        data = urllib.request.urlopen(req, timeout=120).read()
        got = hashlib.sha256(data).hexdigest()
        if got != want:
            sys.exit(f"{url}: sha256 {got} is not the {want} of Cargo.lock")
        dest_root.mkdir(parents=True, exist_ok=True)
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as t:
            t.extractall(dest_root, filter="data")
        for rel, old, new in edits:
            p = d / rel
            s = p.read_text()
            if s.count(old) != 1:
                sys.exit(f"DOES NOT APPLY: {name} {ver} {rel}: {s.count(old)} matches")
            p.write_text(s.replace(old, new, 1))
        print(f"fetched and changed: {name} {ver}")
    else:
        print(f"already there: {name} {ver}")
    entries.append(f'{name}-{ver.split(".")[0]}{ver.split(".")[1]} = {{ package = "{name}", path = "src/tools/wasix-crates/{name}-{ver}" }}\n')
    # where else the crate looks at the env of the target (for the next round)
    for f in sorted(d.rglob("*.rs")):
        for i, line in enumerate(f.read_text().splitlines(), 1):
            if 'target_env' in line and ('"p1"' in line or '"p2"' in line):
                print(f"  {f.relative_to(dest_root)}:{i}: {line.strip()[:110]}")
root = tree / "Cargo.toml"
s = root.read_text()
if "wasix-crates" in s:
    print("already applied: Cargo.toml patch table of the crates")
else:
    table = "".join(entries)
    if re.search(r"(?m)^\[patch\.crates-io\]\n", s):
        s = re.sub(r"(?m)^\[patch\.crates-io\]\n", lambda m: m.group(0) + table, s, count=1)
    else:
        s = s.rstrip("\n") + "\n\n[patch.crates-io]\n" + table
    root.write_text(s)
    print("applied: Cargo.toml patch table of the crates")
