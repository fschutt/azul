#!/usr/bin/env python3
"""wasix-relax.py <source folder> <cargo log>

The WASIX registry holds older versions of crates than crates.io. When cargo says that a
project asks for a version the registry lacks, this lowers that requirement in the project's
own manifests to the newest version the registry has. Exit 0 when a manifest changed.
It does not touch a requirement of a crate from the registry: that one has to be handled by hand."""
import pathlib
import re
import sys

src = pathlib.Path(sys.argv[1])
log = open(sys.argv[2], errors="replace").read()

m = re.search(r"failed to select a version for the requirement `([A-Za-z0-9_-]+) = \"([^\"]+)\"`", log)
if not m:
    sys.exit(1)
crate, wanted = m.groups()
c = re.search(r"candidate versions found which didn't match: ([0-9][^,\s]*)", log)
if not c:
    print(f"relax: {crate} {wanted}: the registry lists no version")
    sys.exit(1)
newest = c.group(1).split("+")[0]
by = re.search(r"required by package `([^`]+)`", log)
inside = re.search(r"\((/[^)]+)\)", by.group(1)) if by else None
print(f"relax: {crate} {wanted} is asked for by {by.group(1) if by else '?'}; the registry has up to {newest}")
if not inside:
    print("relax: the package is from the registry: cannot lower it here")
    sys.exit(1)

manifests = {pathlib.Path(inside.group(1)) / "Cargo.toml", src / "Cargo.toml"}
dep = re.compile(rf'^(\s*{re.escape(crate)}\s*=\s*(?:\{{[^}}\n]*?version\s*=\s*)?)"[^"]*"', re.M)
changed = False
for path in manifests:
    if not path.is_file():
        continue
    text = path.read_text()
    new = dep.sub(lambda mm: f'{mm.group(1)}"{newest}"', text)
    if new != text:
        path.write_text(new)
        print(f"relax: {path.relative_to(src)}: {crate} = {newest}")
        changed = True
if not changed:
    print("relax: no line to change in", ", ".join(str(p) for p in manifests))
sys.exit(0 if changed else 1)
