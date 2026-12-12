#!/usr/bin/env python3
"""port.py <grit source folder>: lets grit's file code build for WASIX.

Adds grit-lib/src/wasix_compat.rs (next to this script) and points every use of
std::os::unix::fs (PermissionsExt, MetadataExt, OpenOptionsExt, FileTypeExt, symlink) and
fs::set_permissions at it. On other systems the module hands out the real std::os::unix, so
the program is the same there. Run it once and keep the result as a patch."""
import pathlib
import re
import shutil
import sys

src = pathlib.Path(sys.argv[1])
here = pathlib.Path(__file__).parent
lib = src / "grit-lib/src"
shutil.copy(here / "wasix_compat.rs", lib / "wasix_compat.rs")
lib_rs = lib / "lib.rs"
text = lib_rs.read_text()
if "pub mod wasix_compat;" not in text:
    # the WASI extensions of std are not stable
    text = '#![cfg_attr(target_os = "wasi", feature(wasi_ext))]\n' + text
    lib_rs.write_text(text.rstrip("\n") + "\n\n/// What WASIX lacks of std::os::unix.\npub mod wasix_compat;\n")

names = ("PermissionsExt", "MetadataExt", "OpenOptionsExt", "FileTypeExt")
changed = 0
for path in sorted(src.glob("*/src/**/*.rs")) + sorted(src.glob("*/src/*.rs")):
    if path == lib / "wasix_compat.rs" or "/tests/" in str(path) or path.name.endswith("_test.rs"):
        continue
    root = "crate" if lib in path.parents or path.parent == lib else "grit_lib"
    old = path.read_text()
    new = old
    # use std::os::unix::fs::{A, B}; and use std::os::unix::fs::A [as _];
    def use_list(m):
        items = [i.strip() for i in m.group(1).split(",") if i.strip()]
        mine = [i for i in items if i.split(" as ")[0] in names + ("symlink",)]
        rest = [i for i in items if i not in mine]
        lines = []
        if mine:
            lines.append(f"use {root}::wasix_compat::{{{', '.join(mine)}}};" if len(mine) > 1 else f"use {root}::wasix_compat::{mine[0]};")
        if rest:
            lines.append(f"use std::os::unix::fs::{{{', '.join(rest)}}};")
        return "\n".join(lines) if len(lines) < 2 else " ".join(lines)
    new = re.sub(r"use std::os::unix::fs::\{([^}]*)\};", use_list, new)
    new = re.sub(r"use std::os::unix::fs::((?:%s|symlink)(?: as _)?);" % "|".join(names), rf"use {root}::wasix_compat::\1;", new)
    new = re.sub(r"\bstd::os::unix::fs::symlink\(", f"{root}::wasix_compat::symlink(", new)
    new = re.sub(r"(?<![\w:])(?:std::)?fs::set_permissions\(", f"{root}::wasix_compat::set_permissions(", new)
    # what only unix files import is needed on WASIX too, through the shim
    new = re.sub(r"#\[cfg\(unix\)\]([ \t]*\n[ \t]*use (?:std::os::unix::(?:fs|ffi)|(?:crate|grit_lib)::wasix_compat)::)",
                 r'#[cfg(any(unix, target_os = "wasi"))]\1', new)
    # the executable bit of a patch source: the shim answers it
    new = re.sub(r"#\[cfg\(unix\)\]([ \t]*\n[ \t]*let source_exec_bit\b)",
                 r'#[cfg(any(unix, target_os = "wasi"))]\1', new)
    if new != old:
        path.write_text(new)
        changed += 1
print(f"port: {changed} files changed")
