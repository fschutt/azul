#!/usr/bin/env python3
"""bump.py: set edition 2024 in every tracked manifest that has 2021 (the 2018 webrender crates stay), resolver 3 at the root,
and rust-version 1.100 in every package that has none (cargo's lint unused_dependencies only looks at packages with a rust-version).

Prints the number of manifests it touched. Never commits."""
import re
import subprocess

files = subprocess.run(["git", "ls-files", "*Cargo.toml"], capture_output=True, text=True, check=True).stdout.split()
n = 0
rv_added = 0
for f in files:
    s = open(f).read()
    new = s
    if f == "Cargo.toml":
        new = re.sub(r'(?m)^resolver\s*=\s*"2"', 'resolver = "3"', new, count=1)
    else:
        new = re.sub(r'(?m)^edition\s*=\s*"2021"', 'edition = "2024"', new, count=1)
        if "[package]" in new and not re.search(r"(?m)^rust-version\s*=", new):
            m = re.search(r'(?m)^edition\s*=\s*"20\d\d"[^\n]*\n', new)
            if m:
                new = new[: m.end()] + 'rust-version = "1.100"\n' + new[m.end():]
                rv_added += 1
    if new != s:
        open(f, "w").write(new)
        n += 1
print("bump: %d manifests changed, rust-version added to %d" % (n, rv_added))
