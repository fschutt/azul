#!/usr/bin/env python3
"""Sections, exports and imports of a PE file, and symbols.tsv from an MSVC link map.

    python3 scripts/size_analysis/pe_info.py azul.dll [--map azul.map --tsv symbols.tsv]

Build the map with: cargo rustc --profile prod-release -p azul-dll --features dist --lib -- -C link-arg=/MAP:azul.map
A Windows build has no symbol table in the DLL, so the sizes come from the distance between the map's public symbols.
Names are demangled with `rustfilt` when it is installed.
"""
import argparse
import re
import shutil
import struct
import subprocess


def pe_sections(data):
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    assert data[pe:pe + 4] == b"PE\0\0", "not a PE file"
    nsec, = struct.unpack_from("<H", data, pe + 6)
    opt_size, = struct.unpack_from("<H", data, pe + 20)
    opt = pe + 24
    magic, = struct.unpack_from("<H", data, opt)
    dd = opt + (112 if magic == 0x20B else 96)
    dirs = [struct.unpack_from("<II", data, dd + 8 * i) for i in range(16)]
    secs = []
    off = opt + opt_size
    for i in range(nsec):
        name = data[off:off + 8].rstrip(b"\0").decode("latin1")
        vsize, vaddr, rawsize, rawptr = struct.unpack_from("<IIII", data, off + 8)
        secs.append((name, vsize, vaddr, rawsize, rawptr))
        off += 40
    return secs, dirs


def rva_to_off(secs, rva):
    for name, vsize, vaddr, rawsize, rawptr in secs:
        if vaddr <= rva < vaddr + max(vsize, rawsize):
            return rawptr + rva - vaddr
    return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("dll")
    ap.add_argument("--map")
    ap.add_argument("--tsv")
    args = ap.parse_args()
    data = open(args.dll, "rb").read()
    secs, dirs = pe_sections(data)
    print(f"{args.dll}: {len(data):,} bytes")
    for name, vsize, vaddr, rawsize, rawptr in sorted(secs, key=lambda s: -s[3]):
        print(f"  {name:10} raw {rawsize:12,}  virtual {vsize:12,}")
    exp_rva, exp_size = dirs[0]
    if exp_rva:
        o = rva_to_off(secs, exp_rva)
        n_funcs, n_names = struct.unpack_from("<II", data, o + 20)
        names_rva = struct.unpack_from("<I", data, o + 32)[0]
        no = rva_to_off(secs, names_rva)
        total = 0
        non_az = []
        for i in range(n_names):
            r = struct.unpack_from("<I", data, no + 4 * i)[0]
            p = rva_to_off(secs, r)
            e = data.index(b"\0", p)
            nm = data[p:e].decode("latin1")
            total += len(nm) + 1
            if not nm.startswith(("Az", "az_", "Py")):
                non_az.append(nm)
        print(f"exports: {n_funcs:,} functions, {n_names:,} names, {total:,} bytes of names, export table {exp_size:,} bytes")
        print("  not Az*/az_*/Py*: " + ", ".join(sorted(non_az)[:60]))
    imp_rva, imp_size = dirs[1]
    if imp_rva:
        o = rva_to_off(secs, imp_rva)
        dlls = []
        while True:
            name_rva = struct.unpack_from("<I", data, o + 12)[0]
            if not name_rva:
                break
            p = rva_to_off(secs, name_rva)
            dlls.append(data[p:data.index(b"\0", p)].decode("latin1"))
            o += 20
        print(f"imports: {len(dlls)} dlls: " + ", ".join(dlls))
    if args.map and args.tsv:
        map_to_tsv(args.map, args.tsv)


def map_to_tsv(path, out):
    text = open(path, errors="replace").read().splitlines()
    sections = {}
    i = 0
    while i < len(text) and "Start" not in text[i]:
        i += 1
    i += 1
    rx = re.compile(r"^\s*([0-9a-f]{4}):([0-9a-f]{8}) ([0-9a-f]{8})H (\S+)\s+(\S+)")
    while i < len(text):
        m = rx.match(text[i])
        if m:
            sections.setdefault(int(m.group(1), 16), []).append((int(m.group(2), 16), int(m.group(3), 16), m.group(4).split("$")[0]))
        elif sections and text[i].strip().startswith("Address") and "Publics" in text[i]:
            break
        i += 1
    sym = re.compile(r"^\s*([0-9a-f]{4}):([0-9a-f]{8})\s+(\S+)\s+([0-9a-f]{8,16})\s+(?:f|i|\s)\s*(?:\S+)?")
    flat = []
    for line in text[i:]:
        m = sym.match(line)
        if m:
            flat.append((int(m.group(1), 16), int(m.group(2), 16), m.group(3)))
    names = [n for _, _, n in flat]
    dem = names
    if shutil.which("rustfilt"):
        p = subprocess.run(["rustfilt"], input="\n".join(names) + "\n", capture_output=True, text=True, errors="replace")
        if p.returncode == 0 and len(p.stdout.splitlines()) == len(names):
            dem = p.stdout.splitlines()
    items = {}
    for (idx, off, _), d in zip(flat, dem):
        items.setdefault(idx, []).append((off, d))
    n = 0
    with open(out, "w") as f:
        for idx, lst in items.items():
            secs = sections.get(idx, [])
            end = max((o + l for o, l, _ in secs), default=0)
            sname = secs[0][2] if secs else str(idx)
            lst.sort()
            for j, (off, name) in enumerate(lst):
                nxt = lst[j + 1][0] if j + 1 < len(lst) else end
                f.write(f"{off:x}\t{max(nxt - off, 0)}\tt\t{sname}\t{name}\n")
                n += 1
    print(f"{n:,} map symbols written to {out}")


if __name__ == "__main__":
    main()
