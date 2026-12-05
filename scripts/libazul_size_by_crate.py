#!/usr/bin/env python3
"""Per-crate size table of an unstripped libazul (ELF or Mach-O), read from its symbol table.

The shipped libazul is built with `strip = "symbols"` and has no symbol table.
Build one that keeps it:

    CARGO_PROFILE_PROD_RELEASE_STRIP=none \\
        cargo build --profile prod-release -p azul-dll --features dist
    python3 scripts/libazul_size_by_crate.py target/prod-release/libazul.so

Stripping removes only the symbol table. The machine code is the same as in the shipped file.

Every symbol is named after a crate in two columns:
  defined  The crate that starts the symbol path. `core::ptr::drop_in_place<azul_core::Dom>` is `core`.
  owner    For a symbol of core, alloc or std, the first other crate in its type arguments.
           The same symbol is `azul_core`. Else the same as `defined`.
`owner` tells whose code it is. `defined` tells which crate to optimize.

Sizes come from the symbol sizes. Whatever has no symbol is "unattributed". That is the
relocation tables, the unwind tables, the dynamic symbol table and anonymous constants.

    --top N      rows to print (default 60)
    --json PATH  also write every row as JSON
"""
import argparse
import collections
import json
import os
import re
import shutil
import subprocess
import sys

STD = {"core", "alloc", "std", "compiler_builtins", "panic_unwind", "panic_abort", "unwind", "hashbrown"}
# A crate name in a path: an identifier before `::` that is not itself behind a `::`.
IDENT = re.compile(r"(?<![A-Za-z0-9_:])([A-Za-z_][A-Za-z0-9_]*)::")
# Symbols that LTO renamed keep the legacy escapes but lost the `_ZN` frame: `_$LT$a..b$u20$as$u20$T$GT$::f::h<hash>`.
ESCAPES = {
    "$LT$": "<", "$GT$": ">", "$u20$": " ", "$C$": ",", "$RF$": "&", "$LP$": "(", "$RP$": ")", "$BP$": "*", "$SP$": "@",
    "$u7b$": "{", "$u7d$": "}", "$u5b$": "[", "$u5d$": "]", "$u27$": "'", "$u3b$": ";", "$u2b$": "+", "$u22$": '"',
}
ESCAPE = re.compile(r"\$(?:LT|GT|C|RF|LP|RP|BP|SP|u[0-9a-f]{2})\$")
HASH = re.compile(r"(::h[0-9a-f]{16}|\.llvm\.\d+)$")
TEXT = set("TtWw")
RODATA = set("Rr")
DATA = set("DdVv")
BSS = set("Bbs")


def nm_tool():
    for name in (os.environ.get("NM"), "llvm-nm", "nm"):
        if name and shutil.which(name):
            return name
    sys.exit("no nm in PATH (set NM=...)")


def read_symbols(path):
    """(kind, size, demangled name) of every defined symbol with a size."""
    cmd = [nm_tool(), "--print-size", "--defined-only", "--demangle", path]
    proc = subprocess.run(cmd, capture_output=True, text=True, errors="replace")
    if proc.returncode != 0:
        sys.exit(f"{' '.join(cmd)} failed: {proc.stderr.strip()[:300]}")
    for line in proc.stdout.splitlines():
        parts = line.split(None, 3)
        if len(parts) < 4 or len(parts[2]) != 1:
            continue
        try:
            size = int(parts[1], 16)
        except ValueError:
            continue
        if size:
            yield parts[2], size, parts[3]


def clean(name):
    """The readable path of a symbol: legacy escapes resolved, trailing hash cut."""
    if "$" in name:
        name = name[1:] if name.startswith("_$") else name
        name = ESCAPE.sub(lambda m: ESCAPES.get(m.group(0), m.group(0)), name).replace("..", "::")
    return HASH.sub("", name)


def head_crate(name):
    """The crate a symbol path starts with, `<A as B>::f` counted as A."""
    s = name
    while s.startswith("<") or s.startswith("&") or s.startswith("*") or s.startswith("dyn ") or s.startswith("mut "):
        s = s[1:] if s[0] in "<&*" else s.split(" ", 1)[1]
    m = IDENT.match(s)
    if m:
        return m.group(1)
    word = re.match(r"[A-Za-z_][A-Za-z0-9_]*", s)
    return word.group(0) if word else "?"


def owner_crate(name, defined):
    if defined not in STD:
        return defined
    for m in IDENT.finditer(name):
        if m.start() == 0 or name[m.start() - 1] == "<" and m.start() == 1:
            continue  # the head of the path itself
        c = m.group(1)
        if c not in STD and c not in ("self", "super", "crate") and not c[0].isupper():
            return c
    return defined


def classify(kind):
    if kind in TEXT:
        return "text"
    if kind in RODATA:
        return "rodata"
    if kind in DATA:
        return "data"
    if kind in BSS:
        return "bss"
    return None


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("lib")
    ap.add_argument("--top", type=int, default=60)
    ap.add_argument("--json")
    args = ap.parse_args()

    file_size = os.path.getsize(args.lib)
    by_defined = collections.defaultdict(lambda: collections.Counter())
    by_owner = collections.defaultdict(lambda: collections.Counter())
    by_export = collections.defaultdict(lambda: [0, 0])  # C ABI method name -> [count, bytes]
    seen = 0
    for kind, size, name in read_symbols(args.lib):
        cls = classify(kind)
        if cls is None:
            continue
        seen += 1
        name = clean(name)
        if name.startswith(".L") or name.startswith("anon.") or ".Lanon" in name:
            d = o = "(anonymous constants)"
        elif name.startswith("Az") and "::" not in name:
            d = o = "azul C ABI (Az*)"
            if cls == "text":
                method = name.rsplit("_", 1)[-1] if "_" in name else "(constructor-less)"
                by_export[method][0] += 1
                by_export[method][1] += size
        else:
            d = head_crate(name)
            o = owner_crate(name, d)
        by_defined[d][cls] += size
        by_owner[o][cls] += size
    if not seen:
        sys.exit("no sized symbols: the file is stripped (build with CARGO_PROFILE_PROD_RELEASE_STRIP=none)")

    total = sum(sum(c.values()) for c in by_owner.values())
    print(f"{args.lib}: {file_size:,} bytes, {total:,} bytes in sized symbols, {file_size - total:,} unattributed")
    for title, table in (("OWNER (type arguments looked through)", by_owner), ("DEFINED (head of the path)", by_defined)):
        print(f"\n{title}")
        print(f"{'crate':32} {'text':>12} {'rodata':>12} {'data':>11} {'total':>12} {'share':>6}")
        rows = sorted(table.items(), key=lambda kv: -sum(kv[1].values()))
        for crate, c in rows[: args.top]:
            t = sum(c.values())
            print(f"{crate[:32]:32} {c['text']:12,} {c['rodata']:12,} {c['data'] + c['bss']:11,} {t:12,} {100.0 * t / total:5.1f}%")
        rest = rows[args.top :]
        if rest:
            t = sum(sum(c.values()) for _, c in rest)
            print(f"{'(' + str(len(rest)) + ' more crates)':32} {'':12} {'':12} {'':11} {t:12,} {100.0 * t / total:5.1f}%")
    if by_export:
        total_exports = sum(v[1] for v in by_export.values())
        print(f"\nC ABI EXPORTS by method name ({sum(v[0] for v in by_export.values()):,} functions, {total_exports:,} bytes of code)")
        print(f"{'method':32} {'functions':>10} {'bytes':>12} {'bytes/fn':>9}")
        for method, (n, b) in sorted(by_export.items(), key=lambda kv: -kv[1][1])[: args.top // 2]:
            print(f"{method[:32]:32} {n:10,} {b:12,} {b // n:9,}")
    if args.json:
        with open(args.json, "w", encoding="utf-8") as f:
            json.dump({"file": args.lib, "file_size": file_size, "owner": {k: dict(v) for k, v in by_owner.items()},
                       "defined": {k: dict(v) for k, v in by_defined.items()}}, f, indent=1)


if __name__ == "__main__":
    main()
