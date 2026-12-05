#!/usr/bin/env python3
"""symbols.tsv of an unstripped Mach-O library (dylib), for text_from_tsv.py.

    python3 scripts/size_analysis/macho_to_tsv.py libazul.dylib symbols.tsv

A Mach-O symbol table has no sizes. The size of a symbol is the distance to the next symbol of the same section,
the last one reaches the end of the section. Names are demangled with `rustfilt` when it is installed
(`cargo install rustfilt`). Columns: address, size, kind, section, demangled name.
"""
import re
import shutil
import subprocess
import sys

SEG = re.compile(r"^Segment (\w+):")
SEC = re.compile(r"Section ([\w.]+): (\d+) \(addr 0x([0-9a-f]+) offset (\d+)\)")
SYM = re.compile(r"^([0-9a-f]{8,16}) \((\w+),([\w.]+)\) (?:non-external|external|private external|weak external)(?: \[[^\]]*\])* (?:\[[^\]]*\] )?(.*)$")


def main():
    lib, out = sys.argv[1], sys.argv[2]
    sections = {}
    seg = ""
    for line in subprocess.run(["size", "-m", "-l", lib], capture_output=True, text=True).stdout.splitlines():
        m = SEG.match(line)
        if m:
            seg = m.group(1)
            continue
        m = SEC.search(line)
        if m:
            sections[(seg, m.group(1))] = (int(m.group(3), 16), int(m.group(2)))
    print("sections:")
    for (seg, name), (addr, size) in sorted(sections.items(), key=lambda kv: -kv[1][1])[:20]:
        print(f"  {seg},{name:20} {size:12,}")
    syms = []
    for line in subprocess.run(["nm", "-n", "-m", lib], capture_output=True, text=True, errors="replace").stdout.splitlines():
        m = SYM.match(line)
        if not m:
            continue
        addr, seg, sec, name = int(m.group(1), 16), m.group(2), m.group(3), m.group(4)
        if (seg, sec) in sections:
            syms.append((addr, seg, sec, name))
    names = [s[3] for s in syms]
    demangled = names
    if shutil.which("rustfilt"):
        p = subprocess.run(["rustfilt"], input="\n".join(n[1:] if n.startswith("__ZN") else n for n in names) + "\n",
                           capture_output=True, text=True, errors="replace")
        if p.returncode == 0 and len(p.stdout.splitlines()) == len(names):
            demangled = p.stdout.splitlines()
    by_sec = {}
    for i, (addr, seg, sec, name) in enumerate(syms):
        by_sec.setdefault((seg, sec), []).append((addr, demangled[i]))
    n = 0
    with open(out, "w") as f:
        for (seg, sec), lst in by_sec.items():
            base, size = sections[(seg, sec)]
            end = base + size
            lst.sort()
            for j, (addr, name) in enumerate(lst):
                nxt = lst[j + 1][0] if j + 1 < len(lst) else end
                kind = "t" if sec == "__text" else "r" if "const" in sec or "str" in sec else "d"
                f.write(f"{addr:x}\t{max(nxt - addr, 0)}\t{kind}\t{seg},{sec}\t{name}\n")
                n += 1
    print(f"{n:,} symbols written to {out}")


if __name__ == "__main__":
    main()
