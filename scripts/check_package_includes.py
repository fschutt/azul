#!/usr/bin/env python3
"""Fails when an include_bytes!/include_str! of a published crate names a file outside its package.

`cargo package --list` answers "which files ship?" from the manifest alone. Building the .crate instead
would depend on the published azul-core resolving against the local azul-layout, which is false for
most of a release cycle: publish-crates.sh ships azul-css, azul-core and azul-layout in that order.
A test module that reads a file outside the crate must be listed in the `exclude` of its Cargo.toml.

Usage: check_package_includes.py   (run it at the repository root; it needs cargo)
"""
import json
import pathlib
import re
import subprocess
import sys

CRATES = ("azul-core", "azul-layout")
INCLUDE = re.compile(r'include_(bytes|str)!\s*\(\s*"([^"]+)"')


def resolve(here: pathlib.PurePosixPath, rel: str) -> str:
    parts: list[str] = []
    for part in (here / rel).parts:
        if part == "..":
            if parts:
                parts.pop()
        else:
            parts.append(part)
    return "/".join(parts)


def main() -> int:
    md = json.loads(
        subprocess.run(
            ["cargo", "metadata", "--format-version=1", "--no-deps"],
            capture_output=True, text=True, check=True,
        ).stdout
    )
    roots = {p["name"]: pathlib.Path(p["manifest_path"]).parent for p in md["packages"]}
    bad = False
    for crate in CRATES:
        root = roots[crate]
        listing = subprocess.run(
            ["cargo", "package", "-p", crate, "--list", "--allow-dirty"],
            capture_output=True, text=True, check=True,
        ).stdout
        names = {line.strip() for line in listing.splitlines() if line.strip()}
        for rel_name in sorted(n for n in names if n.endswith(".rs")):
            source = root / rel_name
            if not source.is_file():
                continue
            text = source.read_text(encoding="utf-8", errors="replace")
            here = pathlib.PurePosixPath(rel_name).parent
            for macro, rel in INCLUDE.findall(text):
                resolved = resolve(here, rel)
                if resolved not in names:
                    print(
                        f'::error::{crate}: {rel_name} include_{macro}!("{rel}") resolves outside the '
                        f"package ({resolved}). It will not ship. Add the file to `exclude` in its Cargo.toml "
                        "if only a test reads it."
                    )
                    bad = True
        print(f"checked {crate} ({len(names)} packaged files)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
