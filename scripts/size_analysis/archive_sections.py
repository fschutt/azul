#!/usr/bin/env python3
"""Sections and members of a static library (ELF .a): where the bytes of the archive go.

    python3 scripts/size_analysis/archive_sections.py libazul.a [--top N]

Needs GNU binutils (readelf, nm). Sections of all members are added up by name, with the numbers
after the first dot of a function section cut off (`.text._ZN4core3fmt...` is `.text.*`).
"""
import argparse
import collections
import os
import re
import subprocess
import sys


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("lib")
    ap.add_argument("--top", type=int, default=25)
    args = ap.parse_args()
    out = subprocess.run(["readelf", "-SW", args.lib], capture_output=True, text=True, errors="replace").stdout
    sec = re.compile(r"^\s*\[\s*\d+\]\s+(\S+)\s+(\S+)\s+[0-9a-f]+\s+[0-9a-f]+\s+([0-9a-f]+)")
    by_name = collections.Counter()
    by_member = collections.Counter()
    member = None
    members = 0
    for line in out.splitlines():
        if line.startswith("File:"):
            member = line.split("(", 1)[-1].rstrip(")")
            members += 1
            continue
        m = sec.match(line)
        if m and m.group(2) != "NULL":
            name, size = m.group(1), int(m.group(3), 16)
            for prefix in (".text.", ".rodata.", ".data.rel.ro.", ".data.", ".eh_frame", ".rela.text.", ".rela.rodata.", ".rela.data.rel.ro.", ".rela.", ".debug_", ".gcc_except_table.", ".tbss.", ".tdata.", ".bss."):
                if name.startswith(prefix):
                    name = prefix + "*"
                    break
            by_name[name] += size
            by_member[member] += size
    size = os.path.getsize(args.lib)
    print(f"{args.lib}: {size:,} bytes, {members:,} members, {sum(by_name.values()):,} bytes in sections")
    for name, n in by_name.most_common(args.top):
        print(f"  {name:28} {n:14,}")
    print("  biggest members:")
    for name, n in by_member.most_common(12):
        print(f"  {n:14,}  {name}")
    syms = subprocess.run(["nm", "--defined-only", "-g", args.lib], capture_output=True, text=True, errors="replace").stdout.splitlines()
    print(f"  global defined symbols: {len([l for l in syms if l and not l.endswith(':')]):,}")


if __name__ == "__main__":
    main()
