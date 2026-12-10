#!/usr/bin/env python3
"""Measurement only (ci-wip/test-timing): fold the plain tests/*.rs files of one crate into tests/all.rs.

usage: fold.py <crate dir> ...

Each file becomes `#[path = "name.rs"] mod name;` of tests/all.rs: the file is not edited, its own `mod common;`
still finds tests/common(.rs|/mod.rs). Files that are already a [[test]] entry, that have their own `main`, that touch the
environment, the working directory or a child process, or that hold process-wide statics, stay separate targets.
The manifest gets `autotests = false`, one [[test]] entry for `all` and one per file that stays separate.
"""
import os
import re
import sys

HAZARD = [
    r"crate::",
    r"fn\s+main\s*\(",
    r"^#!\[cfg\(",
    r"set_var\(|remove_var\(",
    r"OnceLock|OnceCell|lazy_static|thread_local!|static\s+mut\s|static\s+[A-Z_]+:\s*(std::sync::)?(Atomic|Mutex|RwLock)",
    r"current_exe\(|process::Command|Command::new",
    r"set_current_dir",
]

def registered_paths(text, crate):
    paths = set()
    for block in re.split(r"^\[\[test\]\]\s*$", text, flags=re.M)[1:]:
        m = re.search(r'^path\s*=\s*"([^"]+)"', block.split("\n[")[0], re.M)
        if m:
            paths.add(os.path.normpath(os.path.join(crate, m.group(1))))
    return paths

def fold(crate):
    manifest_path = os.path.join(crate, "Cargo.toml")
    text = open(manifest_path).read()
    registered = registered_paths(text, crate)
    tests = os.path.join(crate, "tests")
    folded, kept = [], []
    for name in sorted(os.listdir(tests)):
        path = os.path.join(tests, name)
        if os.path.isdir(path):
            if os.path.exists(os.path.join(path, "main.rs")) and os.path.normpath(os.path.join(path, "main.rs")) not in registered:
                kept.append((name, f"tests/{name}/main.rs"))
            continue
        if not name.endswith(".rs") or name == "all.rs":
            continue
        if os.path.normpath(path) in registered:
            continue
        src = open(path, errors="replace").read()
        if any(re.search(h, src, re.M) for h in HAZARD):
            kept.append((name[:-3], f"tests/{name}"))
        else:
            folded.append(name[:-3])
    with open(os.path.join(tests, "all.rs"), "w") as out:
        out.write("// measurement: the plain integration files of the crate as modules of one binary\n")
        for m in folded:
            out.write(f'#[path = "{m}.rs"]\nmod {m};\n')
    extra = '\n[[test]]\nname = "all"\npath = "tests/all.rs"\n'
    for name, p in kept:
        extra += f'\n[[test]]\nname = "{name}"\npath = "{p}"\n'
    if not re.search(r"^autotests\s*=", text, re.M):
        text = re.sub(r"^\[package\]\s*$", "[package]\nautotests = false", text, count=1, flags=re.M)
    open(manifest_path, "w").write(text.rstrip("\n") + "\n" + extra)
    print(f"{crate}: {len(folded)} files folded into tests/all.rs, {len(kept)} kept separate, {len(registered)} already registered")

for c in sys.argv[1:]:
    fold(c)
