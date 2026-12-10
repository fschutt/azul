#!/usr/bin/env python3
"""sweep.py: the mechanical part of the 2024 migration that the Linux `cargo fix` cannot see (code behind cfg for other platforms).
Edition 2024 wants `#[unsafe(no_mangle)]`, `#[unsafe(export_name = ..)]`, `#[unsafe(link_section = ..)]` and `unsafe extern "C" { }`.
All of it is valid on edition 2021 since 1.82, so the sweep can land before any edition change.
Skips comment lines and the vendored webrender tree. Prints the number of sites per kind and per top directory, and the files by platform dir."""
import collections
import re
import subprocess

files = subprocess.run(["git", "ls-files", "*.rs"], capture_output=True, text=True, check=True).stdout.split()
RULES = [
    ("no_mangle", re.compile(r"#\[no_mangle\]"), "#[unsafe(no_mangle)]"),
    ("export_name", re.compile(r'#\[export_name\s*=\s*("[^"]*")\s*\]'), r"#[unsafe(export_name = \1)]"),
    ("link_section", re.compile(r'#\[link_section\s*=\s*("[^"]*")\s*\]'), r"#[unsafe(link_section = \1)]"),
    ("cfg_attr_no_mangle", re.compile(r"(cfg_attr\([^\]\n]*?,\s*)no_mangle(\s*\)\])"), r"\1unsafe(no_mangle)\2"),
    ("extern_block", re.compile(r'^(\s*)extern\s+("(?:C|system|C-unwind|system-unwind|cdecl|stdcall|fastcall)")\s*\{'), r"\1unsafe extern \2 {"),
    ("extern_block_bare", re.compile(r"^(\s*)extern\s*\{"), r"\1unsafe extern {"),
]
kinds = collections.Counter()
by_dir = collections.Counter()
by_sub = collections.Counter()
touched = 0
for f in files:
    if f.startswith("webrender/") or f.startswith("rust-modern-run/"):
        continue
    try:
        text = open(f, encoding="utf-8", newline="").read()
    except (UnicodeDecodeError, OSError):
        continue
    out = []
    changed = False
    for line in text.split("\n"):
        st = line.lstrip()
        if not st.startswith("//"):
            for name, rx, rep in RULES:
                new, n = rx.subn(rep, line)
                if n:
                    kinds[name] += n
                    by_dir[f.split("/")[0]] += n
                    parts = f.split("/")
                    by_sub["/".join(parts[:4])] += n
                    line = new
                    changed = True
        out.append(line)
    if changed:
        open(f, "w", encoding="utf-8", newline="").write("\n".join(out))
        touched += 1
print("sweep: %d files changed" % touched)
for k, n in kinds.most_common():
    print("  %-20s %5d" % (k, n))
print("  by top directory:", ", ".join("%s %d" % kv for kv in by_dir.most_common(12)))
print("  by path (4 levels):")
for k, n in by_sub.most_common(25):
    print("    %5d  %s" % (n, k))
