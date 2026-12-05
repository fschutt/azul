#!/usr/bin/env python3
"""The text analysis (sections 2 to 4 of analyze_elf.py) from a symbols.tsv, without the library.

    python3 scripts/size_analysis/text_from_tsv.py symbols.tsv[.xz] [--top N] [--section .text]

symbols.tsv has the columns: address (hex), size, kind, section, demangled name.
"""
import argparse
import lzma
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import analyze_elf as a  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("tsv")
    ap.add_argument("--top", type=int, default=45)
    ap.add_argument("--section", default=".text")
    args = ap.parse_args()
    opener = lzma.open if args.tsv.endswith(".xz") else open
    syms = []
    with opener(args.tsv, "rt", errors="replace") as f:
        for line in f:
            p = line.rstrip("\n").split("\t", 4)
            if len(p) < 5:
                continue
            s = a.Sym(int(p[0], 16), int(p[1]), p[2], p[4])
            s.sec = type("S", (), {"name": p[3]})()
            syms.append(s)
    text = [s for s in syms if s.size and s.sec.name == args.section]
    total = sum(s.size for s in text)
    print(f"{len(text):,} sized symbols in {args.section}, {total:,} bytes")
    a.analyze_text(text, total, args.top)
    by_type(text, args.top)


def type_of(name, key, ty):
    """The Rust type a function belongs to: the impl type, or the first type argument of a generic helper."""
    t = ty
    if name.startswith("Az") and "::" not in name:
        return "Az" + name[2:].split("_")[0] + " (C ABI)"
    t = t.strip()
    while t.startswith(("&", "mut ", "dyn ", "*const ", "*mut ")):
        t = t.split(" ", 1)[1] if " " in t and not t.startswith("&") else t[1:]
    depth = 0
    end = len(t)
    for i, c in enumerate(t):
        if c in "<([":
            depth += 1
        elif c in ">)]":
            depth -= 1
        elif c == "," and depth == 0:
            end = i
            break
    t = t[:end]
    j = t.find("<")
    return t[:j] if j > 0 else t


def by_type(text, top):
    """The bytes of every function that belongs to one type, split by the trait it implements."""
    import collections
    tot = collections.defaultdict(lambda: [0, 0])
    fam = collections.defaultdict(lambda: collections.defaultdict(int))
    for s in text:
        key, ty = a.key_of(s.name)
        t = type_of(s.name, key, ty)
        if not t or t == "T":
            continue
        tot[t][0] += 1
        tot[t][1] += s.size
        fam[t][a.family_of(key) if not s.name.startswith("Az") else "Az*"] += s.size
    print("\n== 4b. BY TYPE (impl type or first type argument, generics erased)")
    for t, (n, b) in sorted(tot.items(), key=lambda kv: -kv[1][1])[:top * 2]:
        parts = ", ".join(f"{f} {v // 1000}K" for f, v in sorted(fam[t].items(), key=lambda kv: -kv[1])[:5])
        print(f"  {b:10,} {n:6,}  {t[:70]:70}  {parts}")


if __name__ == "__main__":
    main()
