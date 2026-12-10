#!/usr/bin/env python3
"""Measurement only (ci-wip/test-timing): fold the plain tests/*.rs files of one crate into tests/all.rs.

usage: fold.py <crate dir> ...

Files that are already a [[test]] entry, and files that would change meaning as a module (their own `mod`, `crate::`,
`fn main`, an inner `#![cfg]`, `#[path]`, process-wide state markers), stay separate targets. The manifest gets
`autotests = false`, one [[test]] entry for `all` and one per file that stays separate.
"""
import os
import re
import sys
import tomllib

HAZARD = [
    r"^\s*(pub\s+)?mod\s+\w+\s*(;|\{)",
    r"crate::",
    r"fn\s+main\s*\(",
    r"^#!\[cfg",
    r"#\[path",
    r"set_var\(",
    r"remove_var\(",
    r"OnceLock|OnceCell|lazy_static|thread_local!|static\s+mut\s",
    r"current_exe\(",
    r"std::process::Command",
]

def fold(crate):
    manifest_path = os.path.join(crate, "Cargo.toml")
    text = open(manifest_path).read()
    cfg = tomllib.loads(text)
    registered = {os.path.normpath(os.path.join(crate, t["path"])) for t in cfg.get("test", [])}
    tests = os.path.join(crate, "tests")
    folded, kept = [], []
    for name in sorted(os.listdir(tests)):
        path = os.path.join(tests, name)
        if not (os.path.isfile(path) and name.endswith(".rs")) or name == "all.rs":
            continue
        if os.path.normpath(path) in registered:
            continue
        src = open(path).read()
        if any(re.search(h, src, re.M) for h in HAZARD):
            kept.append(name[:-3])
        else:
            folded.append(name[:-3])
    with open(os.path.join(tests, "all.rs"), "w") as out:
        out.write("// measurement: the plain integration files of the crate as modules of one binary\n")
        for m in folded:
            out.write(f"mod {m};\n")
    extra = '\n[[test]]\nname = "all"\npath = "tests/all.rs"\n'
    for m in kept:
        extra += f'\n[[test]]\nname = "{m}"\npath = "tests/{m}.rs"\n'
    if "autotests" not in text:
        text = re.sub(r"^\[package\]\s*$", "[package]\nautotests = false", text, count=1, flags=re.M)
    open(manifest_path, "w").write(text.rstrip("\n") + "\n" + extra)
    print(f"{crate}: {len(folded)} files folded into tests/all.rs, {len(kept)} kept separate, {len(registered)} already registered")

for c in sys.argv[1:]:
    fold(c)
