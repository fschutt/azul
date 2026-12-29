#!/usr/bin/env python3
"""The programs of others that we install or build in, with the versions of this commit, for `azci alert programs FILE`.

    python3 scripts/ci/used_programs.py > programs.json

Everything is read from the files that decide the versions: Cargo.lock, the list of the tools, the version of the mail server. Nothing is kept here a
second time but the names of the projects that list advisories. A version that cannot be found is an error: it is not "not used".
"""
import json
import pathlib
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[2]
REGISTRY = "registry+https://github.com/rust-lang/crates.io-index"


def main() -> int:
    packages = tomllib.loads((ROOT / "Cargo.lock").read_text())["package"]
    tools = json.loads((ROOT / "libs/azci-tools/tools.json").read_text())
    advisories = tomllib.loads((ROOT / "deny.toml").read_text())["advisories"]

    def crate(name: str) -> str:
        versions = sorted({package["version"] for package in packages if package["name"] == name})
        if len(versions) != 1:
            sys.exit(f"{name}: one version is expected in Cargo.lock, not {versions}")
        return versions[0]

    def tool(name: str) -> str:
        versions = sorted({one["version"] for one in tools["tools"] if one["name"] == name})
        if len(versions) != 1:
            sys.exit(f"{name}: one version is expected in tools.json, not {versions}")
        return versions[0]

    mail = re.search(r'DEFAULT_STALWART: &str = "v([0-9.]+)"', (ROOT / "libs/workspace-core/src/stalwart_plan.rs").read_text())
    if not mail:
        sys.exit("the version of the mail server is not found")
    github = [
        ("Stalwart", mail.group(1), "stalwartlabs/stalwart"),
        ("Wasmer", crate("wasmer"), "wasmerio/wasmer"),
        # Cranelift has its advisories with the project that it is part of, in the versions of that project
        ("Cranelift (Wasmtime)", crate("wasmtime-internal-core"), "bytecodealliance/wasmtime"),
        ("PHP", tool("php"), "php/php-src"),
    ]
    programs = [{"program": name, "version": version, "list": {"at": "github", "project": project}} for name, version, project in github]
    # each major version of Node that jobs can take has a row: `node22`, `node24`
    nodes = sorted(row["version"].lstrip("v") for name, row in tools.items() if re.fullmatch(r"node[0-9]+", name))
    if not nodes:
        sys.exit("no version of Node is found in tools.json")
    programs += [{"program": "Node", "version": version, "list": {"at": "node"}} for version in nodes]
    crates = sorted({(package["name"], package["version"]) for package in packages if package.get("source") == REGISTRY})
    known = sorted(one if isinstance(one, str) else one["id"] for one in advisories.get("ignore", []))
    out = {"programs": programs, "packages": [{"ecosystem": "crates.io", "name": name, "version": version} for name, version in crates], "known": known}
    json.dump(out, sys.stdout, indent=1)
    print()
    return 0


if __name__ == "__main__":
    sys.exit(main())
