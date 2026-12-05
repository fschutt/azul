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


if __name__ == "__main__":
    main()
