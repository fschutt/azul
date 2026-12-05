#!/usr/bin/env python3
"""Where the bytes of an unstripped ELF shared library go, by cause.

    CARGO_PROFILE_PROD_RELEASE_STRIP=none cargo build --profile prod-release -p azul-dll --features dist
    python3 scripts/size_analysis/analyze_elf.py target/prod-release/libazul.so [--out DIR]

Needs GNU binutils (nm, readelf). The code is the same as in the shipped file: stripping removes only the
symbol table. Sections printed:

  1. section table
  2. text by cause: trait method families, generic functions with their type arguments erased, closures
  3. the biggest single functions
  4. function size histogram, and bytes that identical-size copies of one generic function take
  5. data sections (.rodata, .data.rel.ro): named items, gaps with no symbol, windows by entropy, magic numbers
  6. relocations by type and by the section and symbol that holds them
  7. exported symbols, dynamic string table, hash table
  8. unwind tables (.eh_frame) by function family

--out DIR also writes the raw tables (symbols.tsv, dynsyms.txt, relocs.tsv) for later runs.
"""
import argparse
import bisect
import collections
import math
import os
import re
import struct
import subprocess
import sys


def run(cmd):
    p = subprocess.run(cmd, capture_output=True, text=True, errors="replace")
    if p.returncode != 0:
        sys.exit(f"{' '.join(cmd)} failed: {p.stderr.strip()[:400]}")
    return p.stdout


def mb(n):
    return f"{n / 1e6:8.2f}"


# ---------------------------------------------------------------- sections

SEC = re.compile(
    r"^\s*\[\s*(\d+)\]\s+(\S+)\s+(\S+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s+([0-9a-f]+)\s*(\S*)\s+(\d+)\s+(\d+)\s+(\d+)")


class Sec:
    def __init__(self, m):
        self.idx = int(m.group(1))
        self.name = m.group(2)
        self.type = m.group(3)
        self.addr = int(m.group(4), 16)
        self.off = int(m.group(5), 16)
        self.size = int(m.group(6), 16)
        self.flags = m.group(8)


def read_sections(path):
    secs = []
    for line in run(["readelf", "-SW", path]).splitlines():
        m = SEC.match(line)
        if m and m.group(3) != "NULL":
            secs.append(Sec(m))
    return secs


# ---------------------------------------------------------------- names

HASH = re.compile(r"(::h[0-9a-f]{16}|\.llvm\.\d+)$")
ESC = {"$LT$": "<", "$GT$": ">", "$u20$": " ", "$C$": ",", "$RF$": "&", "$LP$": "(", "$RP$": ")", "$BP$": "*",
       "$SP$": "@", "$u7b$": "{", "$u7d$": "}", "$u5b$": "[", "$u5d$": "]", "$u27$": "'", "$u3b$": ";", "$u2b$": "+", "$u22$": '"'}
ESCRE = re.compile(r"\$(?:LT|GT|C|RF|LP|RP|BP|SP|u[0-9a-f]{2})\$")


def clean(name):
    if "$" in name:
        name = name[1:] if name.startswith("_$") else name
        name = ESCRE.sub(lambda m: ESC.get(m.group(0), m.group(0)), name).replace("..", "::")
    return HASH.sub("", name)


def split_top(s, sep):
    """Index of the first top-level (outside <>, (), []) occurrence of sep in s, or -1."""
    d = 0
    i = 0
    n = len(sep)
    while i < len(s):
        c = s[i]
        if c in "<([":
            d += 1
        elif c in ">)]":
            if c == ">" and i > 0 and s[i - 1] == "-":
                pass
            else:
                d -= 1
        elif d == 0 and s.startswith(sep, i):
            return i
        i += 1
    return -1


def erase(s):
    """s with everything inside <...> removed (the outer brackets stay as `<>`)."""
    s = s.replace("->", "=")
    out = []
    d = 0
    for c in s:
        if c == "<":
            if d == 0:
                out.append("<>")
            d += 1
        elif c == ">":
            d = max(0, d - 1)
        elif d == 0:
            out.append(c)
    return "".join(out)


def match_close(s, start):
    """Index of the `>` that closes the `<` at s[start]."""
    d = 0
    for i in range(start, len(s)):
        c = s[i]
        if c == "<":
            d += 1
        elif c == ">" and s[i - 1] != "-":
            d -= 1
            if d == 0:
                return i
    return -1


def key_of(name):
    """(generic-erased key, impl type or '') of a demangled symbol.

    `<azul_css::Foo as core::fmt::Debug>::fmt` -> (`core::fmt::Debug::fmt`, `azul_css::Foo`).
    `core::ptr::drop_in_place<azul_core::Dom>` -> (`core::ptr::drop_in_place`, `azul_core::Dom`).
    """
    if name.startswith("<"):
        j = match_close(name, 0)
        if j > 0:
            inner, rest = name[1:j], name[j + 1:]
            k = split_top(inner, " as ")
            if k >= 0:
                ty, tr = inner[:k], inner[k + 4:]
                return erase(tr) + erase(rest), ty
            return erase(inner) + erase(rest), inner
    i = name.find("<")
    if i > 0:
        j = match_close(name, i)
        ty = name[i + 1:j] if j > 0 else name[i + 1:]
        return erase(name), ty
    return erase(name), ""


FAMILIES = [
    ("drop_in_place", re.compile(r"drop_in_place")),
    ("Debug::fmt", re.compile(r"core::fmt::Debug::fmt")),
    ("Display::fmt", re.compile(r"core::fmt::Display::fmt")),
    ("Clone::clone", re.compile(r"Clone::(clone|clone_from)$")),
    ("PartialEq::eq/ne", re.compile(r"PartialEq::(eq|ne)$")),
    ("PartialOrd/Ord", re.compile(r"(PartialOrd|Ord)::")),
    ("Hash::hash", re.compile(r"Hash::(hash|hash_slice)$")),
    ("Default::default", re.compile(r"Default::default$")),
    ("serde", re.compile(r"serde")),
    ("From/Into/TryFrom", re.compile(r"(From|Into|TryFrom|TryInto)<?>?::")),
    ("Iterator/IntoIterator", re.compile(r"(Iterator|IntoIterator|DoubleEnded)")),
    ("closure", re.compile(r"\{\{closure\}\}|\{closure")),
    ("core::fmt (not a derive)", re.compile(r"^core::fmt::")),
    ("alloc raw_vec / vec", re.compile(r"^alloc::(raw_vec|vec)::")),
    ("hashbrown / HashMap", re.compile(r"hashbrown|HashMap|HashSet")),
    ("core::slice / str / iter", re.compile(r"^core::(slice|str|iter|array|option|result)::")),
    ("panic machinery", re.compile(r"core::panicking|unwrap_failed|expect_failed|panic_fmt|slice_index|assert_failed|rust_panic|begin_panic|unreachable_display")),
    ("std", re.compile(r"^std::")),
]


def family_of(key):
    for name, rx in FAMILIES:
        if rx.search(key):
            return name
    return "other"


def crate_of(name, ty):
    """First crate path segment of the symbol or of its impl type."""
    for cand in (name, ty):
        m = re.match(r"[<&*\s]*(?:dyn |mut |const )?([A-Za-z_][A-Za-z0-9_]*)::", cand)
        if m and m.group(1) not in ("core", "alloc", "std", "hashbrown", "compiler_builtins"):
            return m.group(1)
    for cand in (ty, name):
        m = re.search(r"(?<![A-Za-z0-9_:])([a-z_][a-z0-9_]*)::[A-Za-z_]", cand)
        while m:
            c = m.group(1)
            if c not in ("core", "alloc", "std", "hashbrown", "compiler_builtins", "self", "super", "crate"):
                return c
            m = re.compile(r"(?<![A-Za-z0-9_:])([a-z_][a-z0-9_]*)::[A-Za-z_]").search(cand, m.end())
    return "(std/core only)"


# ---------------------------------------------------------------- symbols


class Sym:
    __slots__ = ("addr", "size", "kind", "name", "sec")

    def __init__(self, addr, size, kind, name):
        self.addr, self.size, self.kind, self.name, self.sec = addr, size, kind, name, None


def read_symbols(path):
    out = run(["nm", "-n", "-S", "--defined-only", "--demangle", path])
    syms = []
    for line in out.splitlines():
        parts = line.split(None, 3)
        if len(parts) < 3:
            continue
        try:
            addr = int(parts[0], 16)
        except ValueError:
            continue
        if len(parts[1]) == 1:
            size, kind, name = 0, parts[1], (parts[2] if len(parts) > 2 else "")
            if len(parts) > 3:
                name = parts[2] + " " + parts[3]
        else:
            try:
                size = int(parts[1], 16)
            except ValueError:
                continue
            kind, name = parts[2], parts[3] if len(parts) > 3 else ""
        syms.append(Sym(addr, size, kind, clean(name)))
    return syms


def table(title, rows, headers, widths, limit):
    print(f"\n{title}")
    print("  ".join(h.rjust(w) if i else h.ljust(w) for i, (h, w) in enumerate(zip(headers, widths))))
    for r in rows[:limit]:
        print("  ".join((str(c).rjust(w) if i else str(c)[:w].ljust(w)) for i, (c, w) in enumerate(zip(r, widths))))


def analyze_text(text, text_section_size, top):
    """Sections 2 to 4 for a list of sized symbols in the code section."""
    # ---- 2. text by cause
    text_total = sum(s.size for s in text)
    print(f"\n== 2. TEXT BY CAUSE: {len(text):,} functions, {text_total:,} bytes of {text_section_size:,} in .text "
          f"({text_section_size - text_total:,} not in a sized symbol)")
    fam = collections.defaultdict(lambda: [0, 0])
    keyed = collections.defaultdict(lambda: [0, 0, set()])
    ty_by_crate = collections.defaultdict(lambda: collections.defaultdict(lambda: [0, 0]))
    sizes_by_key = collections.defaultdict(collections.Counter)
    az = [0, 0]
    big = []
    for s in text:
        if s.name.startswith("Az") and "::" not in s.name and "<" not in s.name:
            az[0] += 1
            az[1] += s.size
            key, ty = "Az* (C ABI export)", ""
            f = "Az* (C ABI export)"
        else:
            key, ty = key_of(s.name)
            f = family_of(key)
        fam[f][0] += 1
        fam[f][1] += s.size
        k = keyed[key]
        k[0] += 1
        k[1] += s.size
        sizes_by_key[key][s.size] += 1
        c = crate_of(s.name, ty)
        ty_by_crate[f][c][0] += 1
        ty_by_crate[f][c][1] += s.size
        big.append(s)
    rows = sorted(((f, n, b, f"{100.0 * b / text_total:.1f}%") for f, (n, b) in fam.items()), key=lambda r: -r[2])
    table("by family of the function", [(r[0], f"{r[1]:,}", f"{r[2]:,}", r[3]) for r in rows], ["family", "count", "bytes", "share"], [28, 9, 12, 7], 40)
    for f, _, b, _ in rows[:8]:
        crows = sorted(ty_by_crate[f].items(), key=lambda kv: -kv[1][1])[:8]
        print(f"   {f}: " + ", ".join(f"{c} {v[1] / 1e6:.2f}MB/{v[0]}" for c, v in crows))
    rows = sorted(keyed.items(), key=lambda kv: -kv[1][1])
    table("by function with the type arguments erased (the cost of one generic over all its instances)",
          [(k[:110], f"{v[0]:,}", f"{v[1]:,}", f"{v[1] // max(v[0], 1):,}") for k, v in rows], ["function", "copies", "bytes", "avg"], [110, 7, 11, 8], top)

    # ---- 3. biggest single functions
    big.sort(key=lambda s: -s.size)
    print(f"\n== 3. BIGGEST SINGLE FUNCTIONS")
    for s in big[:30]:
        print(f"  {s.size:9,}  {s.name[:150]}")

    # ---- 4. histogram and identical-size copies
    print("\n== 4. FUNCTION SIZES")
    edges = [16, 32, 64, 128, 256, 512, 1024, 4096, 16384, 1 << 30]
    hist = [[0, 0] for _ in edges]
    for s in text:
        for i, e in enumerate(edges):
            if s.size <= e:
                hist[i][0] += 1
                hist[i][1] += s.size
                break
    lo = 0
    for e, (n, b) in zip(edges, hist):
        print(f"  {lo + 1:>6} .. {e if e < 1 << 29 else 'more':>6}  {n:9,} functions  {b:12,} bytes")
        lo = e
    dup = 0
    dups = []
    for k, cnt in sizes_by_key.items():
        for size, n in cnt.items():
            if n > 1 and size >= 32:
                dup += (n - 1) * size
                dups.append(((n - 1) * size, n, size, k))
    dups.sort(reverse=True)
    print(f"\n  functions of one generic with the SAME size (a hint for merging: not proof): {dup:,} bytes beyond the first copies")
    for sv, n, size, k in dups[:25]:
        print(f"  {sv:10,}  {n:5} x {size:7,}  {k[:120]}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("lib")
    ap.add_argument("--out")
    ap.add_argument("--top", type=int, default=45)
    args = ap.parse_args()
    top = args.top
    data = open(args.lib, "rb").read()
    secs = read_sections(args.lib)
    by_name = {s.name: s for s in secs}
    alloc = sorted((s for s in secs if "A" in s.flags and s.type != "NOBITS" or s.name in (".bss",)), key=lambda s: s.addr)
    starts = [s.addr for s in alloc]

    def sec_of(addr):
        i = bisect.bisect_right(starts, addr) - 1
        if i >= 0 and alloc[i].addr <= addr < alloc[i].addr + max(alloc[i].size, 1):
            return alloc[i]
        return None

    print(f"{args.lib}: {len(data):,} bytes")
    print("\n== 1. SECTIONS (bytes, MB)")
    tot = 0
    for s in sorted(secs, key=lambda s: -s.size)[:24]:
        print(f"  {s.name:24} {s.type:12} {s.size:12,} {mb(s.size)}  {s.flags}")
        tot += s.size
    print(f"  (top 24 sections {tot:,}; file {len(data):,})")

    syms = read_symbols(args.lib)
    for s in syms:
        s.sec = sec_of(s.addr)
    sized = [s for s in syms if s.size and s.sec is not None]
    print(f"\n{len(syms):,} symbols, {len(sized):,} with a size")
    if args.out:
        os.makedirs(args.out, exist_ok=True)
        with open(os.path.join(args.out, "symbols.tsv"), "w") as f:
            for s in syms:
                f.write(f"{s.addr:x}\t{s.size}\t{s.kind}\t{s.sec.name if s.sec else '-'}\t{s.name}\n")

    text = [s for s in sized if s.sec.name == ".text"]
    analyze_text(text, by_name[".text"].size, top)

    # ---- 5. data sections
    print("\n== 5. DATA SECTIONS")
    for secname in (".rodata", ".data.rel.ro", ".data", ".gcc_except_table", ".tdata", ".bss"):
        sec = by_name.get(secname)
        if not sec:
            continue
        inside = sorted((s for s in sized if s.sec is sec), key=lambda s: -s.size)
        covered = sum(s.size for s in inside)
        print(f"\n  {secname}: {sec.size:,} bytes, {covered:,} in {len(inside):,} sized symbols ({sec.size - covered:,} without a symbol)")
        if secname in (".rodata", ".data.rel.ro"):
            classes = collections.defaultdict(lambda: [0, 0])
            for s in inside:
                n = s.name
                c = ("anon" if n.startswith(("anon.", ".Lanon", "alloc_")) else "vtable" if n.startswith("vtable") or "vtable" in n[:20]
                     else "static/const" if "::" in n else "other")
                classes[c][0] += 1
                classes[c][1] += s.size
            print("   classes: " + ", ".join(f"{c} {v[1]:,}B/{v[0]:,}" for c, v in sorted(classes.items(), key=lambda kv: -kv[1][1])))
            fam2 = collections.defaultdict(lambda: [0, 0])
            for s in inside:
                key, ty = key_of(s.name)
                fam2[crate_of(s.name, ty) if "::" in s.name else s.name.split(".")[0][:24]][0] += 1
                fam2[crate_of(s.name, ty) if "::" in s.name else s.name.split(".")[0][:24]][1] += s.size
            print("   by crate: " + ", ".join(f"{c} {v[1] / 1e6:.2f}MB" for c, v in sorted(fam2.items(), key=lambda kv: -kv[1][1])[:14]))
            print(f"   top {top} items:")
            for s in inside[:top]:
                off = sec.off + (s.addr - sec.addr)
                raw = data[off:off + 40]
                prev = "".join(chr(b) if 32 <= b < 127 else "." for b in raw)
                print(f"    {s.size:10,}  {s.name[:80]:80}  {prev}")
    # gaps and windows of .rodata / .data.rel.ro (no symbol: string literals, tables)
    for secname in (".rodata", ".data.rel.ro"):
        sec = by_name.get(secname)
        if not sec:
            continue
        raw = data[sec.off:sec.off + sec.size]
        WIN = 1 << 17
        rows = []
        for w in range(0, len(raw), WIN):
            chunk = raw[w:w + WIN]
            cnt = collections.Counter(chunk)
            ent = -sum(c / len(chunk) * math.log2(c / len(chunk)) for c in cnt.values())
            asc = sum(c for b, c in cnt.items() if 32 <= b < 127 or b in (9, 10, 13)) / len(chunk)
            zero = cnt.get(0, 0) / len(chunk)
            rows.append((w, ent, asc, zero))
        print(f"\n  {secname} in windows of {WIN // 1024} KiB: offset, entropy bits/byte, printable share, zero share")
        print("   " + " ".join(f"{w // 1024}K:{e:.1f}/{a:.2f}/{z:.2f}" for w, e, a, z in rows))
    magics = {b"\x89PNG": "png", b"\x00\x01\x00\x00": "ttf", b"OTTO": "otf", b"wOFF": "woff", b"\xff\xd8\xff": "jpeg", b"GIF8": "gif",
              b"\x28\xb5\x2f\xfd": "zstd", b"\x1f\x8b\x08": "gzip", b"\x03\x02\x23\x07": "spirv", b"PK\x03\x04": "zip",
              b"\xfd7zXZ": "xz", b"BM": "bmp?", b"%PDF": "pdf", b"RIFF": "riff", b"ftyp": "mp4", b"OggS": "ogg", b"acsp": "icc",
              b"ttcf": "ttc", b"<svg": "svg", b"<?xml": "xml", b"GLSL": "glsl", b"#version": "glsl-version"}
    print("\n  embedded-file signatures in .rodata / .data.rel.ro / .data (offset in section, kind):")
    for secname in (".rodata", ".data.rel.ro", ".data"):
        sec = by_name.get(secname)
        if not sec:
            continue
        raw = data[sec.off:sec.off + sec.size]
        for sig, kind in magics.items():
            if len(sig) < 4:
                continue
            cnt = raw.count(sig)
            if cnt:
                first = [m.start() for m in re.finditer(re.escape(sig), raw)][:4]
                print(f"    {secname:14} {kind:14} x{cnt:<6} first at {first}")

    # ---- 6. relocations
    print("\n== 6. RELOCATIONS")
    rel = run(["readelf", "-rW", args.lib])
    types = collections.Counter()
    sections_of = collections.defaultdict(collections.Counter)
    per_sym = collections.defaultdict(lambda: [0, 0])
    data_syms = [s for s in sized if s.sec.name in (".data.rel.ro", ".data", ".rodata", ".init_array", ".got", ".data.rel", ".fini_array") or "W" in s.sec.flags]
    data_syms.sort(key=lambda s: s.addr)
    dstarts = [s.addr for s in data_syms]
    relocs_out = open(os.path.join(args.out, "relocs.tsv"), "w") if args.out else None
    cur = None
    for line in rel.splitlines():
        if line.startswith("Relocation section"):
            cur = re.search(r"'([^']+)'", line).group(1)
            continue
        p = line.split()
        if len(p) < 3 or not re.fullmatch(r"[0-9a-f]{8,}", p[0]):
            continue
        off = int(p[0], 16)
        t = p[2]
        types[(cur, t)] += 1
        s = sec_of(off)
        sections_of[t][s.name if s else "?"] += 1
        i = bisect.bisect_right(dstarts, off) - 1
        if i >= 0 and data_syms[i].addr <= off < data_syms[i].addr + data_syms[i].size:
            nm = data_syms[i].name
        else:
            nm = "(no symbol) in " + (s.name if s else "?")
        k, ty = key_of(nm)
        per_sym[k if "::" in nm else nm][0] += 1
        per_sym[k if "::" in nm else nm][1] += 1
        if relocs_out:
            relocs_out.write(f"{off:x}\t{t}\t{nm}\n")
    total_rel = sum(types.values())
    print(f"  {total_rel:,} relocation entries")
    for (sname, t), n in types.most_common(12):
        where = ", ".join(f"{k} {v:,}" for k, v in sections_of[t].most_common(4))
        print(f"   {sname:12} {t:24} {n:9,}  ({n * 24 / 1e6:.2f} MB)  held in: {where}")
    print("  the holders with the most relocation entries:")
    for k, v in sorted(per_sym.items(), key=lambda kv: -kv[1][0])[:30]:
        print(f"   {v[0]:9,}  {k[:130]}")

    # ---- 7. exports
    print("\n== 7. EXPORTED SYMBOLS")
    dyn = run(["nm", "-D", "--defined-only", args.lib]).splitlines()
    names = [l.split()[-1] for l in dyn if l.split()]
    print(f"  {len(names):,} defined dynamic symbols; .dynsym {by_name['.dynsym'].size:,} B, .dynstr {by_name['.dynstr'].size:,} B, "
          f".gnu.hash {by_name.get('.gnu.hash').size if '.gnu.hash' in by_name else 0:,} B, .hash {by_name['.hash'].size if '.hash' in by_name else 0:,} B")
    cls = collections.defaultdict(lambda: [0, 0])
    for n in names:
        c = "Az*" if n.startswith("Az") else "az_*" if n.startswith("az_") else "Py*" if n.startswith(("Py", "_Py")) else "other"
        cls[c][0] += 1
        cls[c][1] += len(n) + 1
    for c, (n, b) in sorted(cls.items(), key=lambda kv: -kv[1][1]):
        print(f"   {c:6} {n:8,} symbols  {b:10,} bytes of names")
    print("  names that are not Az*/az_*/Py*: " + ", ".join(sorted(n for n in names if not n.startswith(("Az", "az_", "Py", "_Py")))[:60]))
    und = run(["nm", "-D", "--undefined-only", args.lib]).splitlines()
    print(f"  {len(und):,} undefined (imported) dynamic symbols")
    if args.out:
        with open(os.path.join(args.out, "dynsyms.txt"), "w") as f:
            f.write("\n".join(sorted(names)) + "\n")
    # Az* names: length distribution and the share of the suffix families
    suffix = collections.defaultdict(lambda: [0, 0])
    for n in names:
        if n.startswith("Az") and "_" in n:
            m = n.rsplit("_", 1)[-1]
            suffix[m][0] += 1
            suffix[m][1] += len(n) + 1
    print("  most frequent Az* method names (count, name bytes): " + ", ".join(
        f"{m} {v[0]:,}/{v[1] // 1000}K" for m, v in sorted(suffix.items(), key=lambda kv: -kv[1][0])[:16]))

    # ---- 8. unwind tables
    print("\n== 8. UNWIND TABLES")
    eh = by_name.get(".eh_frame")
    hdr = by_name.get(".eh_frame_hdr")
    if eh and hdr:
        hraw = data[hdr.off:hdr.off + hdr.size]
        ver, enc_ptr, enc_cnt, enc_tab = hraw[0], hraw[1], hraw[2], hraw[3]
        nfde = struct.unpack_from("<I", hraw, 8)[0] if enc_cnt == 0x03 else (hdr.size - 12) // 8
        print(f"  .eh_frame {eh.size:,} B, .eh_frame_hdr {hdr.size:,} B, {nfde:,} FDEs, {eh.size / max(nfde, 1):.1f} B per FDE")
        fam_eh = collections.defaultdict(lambda: [0, 0])
        text_syms = [s for s in sized if s.sec.name == ".text"]
        text_syms.sort(key=lambda s: s.addr)
        tstarts = [s.addr for s in text_syms]
        for i in range(nfde):
            loc, fde = struct.unpack_from("<ii", hraw, 12 + 8 * i)
            floc = hdr.addr + loc
            faddr = hdr.addr + fde
            off = eh.off + (faddr - eh.addr)
            ln = struct.unpack_from("<I", data, off)[0] + 4
            j = bisect.bisect_right(tstarts, floc) - 1
            if j >= 0 and text_syms[j].addr <= floc < text_syms[j].addr + max(text_syms[j].size, 1):
                nm = text_syms[j].name
                key, ty = key_of(nm)
                c = "Az*" if nm.startswith("Az") and "::" not in nm else crate_of(nm, ty)
            else:
                c = "(no symbol: C code, plt, asm)"
            fam_eh[c][0] += 1
            fam_eh[c][1] += ln
        print("  FDE bytes by crate: " + ", ".join(f"{c} {v[1] / 1e6:.2f}MB/{v[0]:,}" for c, v in sorted(fam_eh.items(), key=lambda kv: -kv[1][1])[:16]))
    print("\n== done")


if __name__ == "__main__":
    main()
