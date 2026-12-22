#!/usr/bin/env python3
"""manifests_built.py - every Cargo.toml of the repository is built by a job (ARCH28 RF32, REVIEW28 T2-2, X-AR4-35).

    python3 scripts/manifests_built.py            check; exit 1 and one line per manifest nothing builds
    python3 scripts/manifests_built.py --list     print every manifest and what builds it

A crate that no job builds rots unseen: the fuzz crate's tokio pin disagreed with the workspace's for a week
and none of its 28 targets compiled, and nothing noticed (T2-2). A manifest counts as built when

  * it is a member of a workspace and a workflow runs `cargo build|check|test|clippy|doc` there with
    `--workspace` (or on the virtual root with no package named), or names the member with `-p <package>`; or
  * a workflow runs such a `cargo` command on it by `--manifest-path <it>` or in its directory
    (`working-directory:`, a `${{ matrix.* }}` in it expanded from the job's matrix).

A manifest outside every workspace (the fuzz crate, the Workers) is built with `--locked` and has its
Cargo.lock beside it. IGNORED lists what no job builds on purpose, with why.

Needs PyYAML and Python 3.11 (tomllib); without them it says SKIP - unless AZ_REQUIRE=1, when that fails.
"""
from __future__ import annotations

import argparse
import fnmatch
import os
import posixpath
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import workflow_lint as wl  # noqa: E402

ROOT = wl.ROOT

# manifest path prefix -> why no job builds it
IGNORED = {
    "planning/": "research benchmarks (IronCalc/FormulaZ experiments): not product code, no job",
}

BUILDERS = {"build", "check", "test", "clippy", "doc", "bench", "run", "zigbuild"}


def manifests(root: Path) -> list[str]:
    try:
        out = subprocess.run(["git", "ls-files", "--cached", "--others", "--exclude-standard", "--", "*Cargo.toml"],
                             cwd=root, capture_output=True, text=True, check=True).stdout.split("\n")
        found = sorted({p for p in out if p.endswith("Cargo.toml")})
        if found:
            return found
    except (OSError, subprocess.CalledProcessError):
        pass
    found = []
    for dirpath, dirs, names in os.walk(root):
        dirs[:] = [d for d in dirs if d not in ("target", ".git", "node_modules")]
        if "Cargo.toml" in names:
            found.append(os.path.relpath(os.path.join(dirpath, "Cargo.toml"), root).replace(os.sep, "/"))
    return sorted(found)


def read_toml(root: Path, rel: str) -> dict:
    import tomllib
    return tomllib.loads((root / rel).read_text(encoding="utf-8"))


def members_of(root: Path, rel: str, doc: dict, all_manifests: set[str]) -> set[str]:
    """The manifests that are members of the workspace whose root manifest is `rel`."""
    base = posixpath.dirname(rel)
    ws = doc.get("workspace") or {}
    out = set()
    for pattern in ws.get("members", []):
        joined = posixpath.normpath(posixpath.join(base, pattern, "Cargo.toml"))
        out |= {m for m in all_manifests if fnmatch.fnmatch(m, joined)}
    for pattern in ws.get("exclude", []):
        joined = posixpath.normpath(posixpath.join(base, pattern, "Cargo.toml"))
        out -= {m for m in out if fnmatch.fnmatch(m, joined)}
    return out


def own_checkout_paths(doc) -> set[str]:
    """The `path:` of this repository's own checkout (azctl-standalone checks it out beside azul)."""
    out = set()
    for jid, job in (doc.get("jobs") or {}).items():
        for s in (job or {}).get("steps") or []:
            if isinstance(s, dict) and str(s.get("uses", "")).startswith("actions/checkout@"):
                w = s.get("with") or {}
                if w.get("path") and not w.get("repository"):
                    out.add(str(w["path"]).strip("/"))
    return out


def expand(value: str, matrix: dict) -> list[str]:
    """`value` with its `${{ matrix.X }}` replaced by each of the matrix's X."""
    m = re.search(r"\$\{\{\s*matrix\.(\w+)\s*\}\}", value)
    if not m:
        return [value]
    options = (matrix or {}).get(m.group(1))
    if not isinstance(options, list):
        return []  # a matrix this script cannot read names nothing
    return [v for o in options for v in expand(value.replace(m.group(0), str(o)), matrix)]


class Built:
    """What the workflows build: manifest -> the lines that build it."""

    def __init__(self):
        self.direct: dict[str, list[str]] = {}       # manifest -> where
        self.workspaces: dict[str, list[str]] = {}   # workspace root manifest -> where `--workspace`
        self.packages: dict[str, list[str]] = {}     # (workspace root manifest, package name) -> where
        self.locked: dict[str, bool] = {}            # manifest -> every building line had --locked


def collect(root: Path, all_manifests: set[str]) -> Built:
    built = Built()
    names: dict[str, str] = {}  # package name -> manifest
    for m in all_manifests:
        pkg = (read_toml(root, m).get("package") or {}).get("name")
        if pkg:
            names[pkg] = m
    for path in wl.files(root):
        if path.name == "action.yml":
            continue
        doc = wl.load(path.read_text(encoding="utf-8"))
        own = own_checkout_paths(doc)
        for jid, job in (doc.get("jobs") or {}).items():
            job = job or {}
            default_dir = ((job.get("defaults") or {}).get("run") or {}).get("working-directory") or "."
            matrix = (job.get("strategy") or {}).get("matrix") or {}
            for k, s in enumerate(job.get("steps") or []):
                if not isinstance(s, dict) or not isinstance(s.get("run"), str):
                    continue
                workdir = str(s.get("working-directory") or default_dir)
                where = f"{path.name} job {jid}: {wl.step_name(s, k)}"
                for cmd in wl.shell_commands(s["run"]):
                    if cmd.name != "cargo" or wl.cargo_sub(cmd) not in BUILDERS:
                        continue
                    a = cmd.argv
                    for wd in expand(workdir, matrix):
                        parts = wd.strip("/").split("/")
                        if parts[0] in own:
                            wd = "/".join(parts[1:]) or "."
                        mp = wl.opt_value(a, ("--manifest-path",))
                        manifest = posixpath.normpath(posixpath.join(wd, mp)) if mp else posixpath.normpath(posixpath.join(wd, "Cargo.toml"))
                        locked = "--locked" in a
                        built.locked[manifest] = built.locked.get(manifest, True) and locked
                        named = []
                        for k2, t in enumerate(a):
                            if t in ("-p", "--package") and k2 + 1 < len(a):
                                named.append(a[k2 + 1])
                            elif t.startswith("--package="):
                                named.append(t.split("=", 1)[1])
                        if "--workspace" in a or "--all" in a:
                            built.workspaces.setdefault(manifest, []).append(where)
                        elif named:
                            for pkg in named:
                                member = names.get(pkg)
                                if member:
                                    built.packages.setdefault(member, []).append(where)
                        else:
                            built.direct.setdefault(manifest, []).append(where)
    return built


def check(root: Path, ignored: dict | None = None) -> tuple[list[str], list[str]]:
    """(findings, the listing)"""
    ignored = IGNORED if ignored is None else ignored
    all_m = set(manifests(root))
    all_m = {m for m in all_m if not any(m.startswith(p) for p in ignored)}
    docs = {m: read_toml(root, m) for m in all_m}
    roots = {m: members_of(root, m, d, all_m) for m, d in docs.items() if "workspace" in d}
    in_workspace = {mem: r for r, ms in roots.items() for mem in ms}
    built = collect(root, all_m)
    findings, listing = [], []
    for m in sorted(all_m):
        how = []
        virtual = "workspace" in docs[m] and "package" not in docs[m]
        if m in built.direct:
            how += built.direct[m]
        if m in built.packages:
            how += built.packages[m]
        ws = in_workspace.get(m)
        if ws and ws in built.workspaces:
            how += [f"{w} (--workspace of {ws})" for w in built.workspaces[ws]]
        if ws and ws in built.direct and "package" not in docs[ws]:
            how += [f"{w} (the default members of {ws})" for w in built.direct[ws]]
        if virtual:
            # a virtual root is built when anything of its workspace is
            how += [f"{x} (member {mem})" for mem in sorted(roots[m])
                    for x in (built.direct.get(mem, []) + built.packages.get(mem, []))[:1]]
            how += [f"{w} (--workspace)" for w in built.workspaces.get(m, [])]
            how += [f"{w} (default members)" for w in built.direct.get(m, [])]
        listing.append(f"{m}: {'; '.join(how[:2]) if how else 'NOTHING'}")
        if not how:
            findings.append(f"{m}: no workflow builds it (it is not built by `cargo ... --workspace` of its workspace, `-p`, "
                            f"`--manifest-path` or a `working-directory:`); add the job or list it in IGNORED with why")
            continue
        if ws is None and "workspace" not in docs[m]:
            if not built.locked.get(m, False):
                findings.append(f"{m}: outside every workspace, so it is built with `--locked` (a lock that no longer matches the manifest must fail, not be rewritten)")
            if not (root / posixpath.dirname(m) / "Cargo.lock").is_file():
                findings.append(f"{m}: outside every workspace and no Cargo.lock beside it")
    for prefix in ignored:
        if not any(p.startswith(prefix) for p in manifests(root)):
            findings.append(f"IGNORED lists {prefix}, which holds no manifest any more")
    return findings, listing


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--root", default=str(ROOT))
    ap.add_argument("--list", action="store_true")
    args = ap.parse_args(argv)
    if wl._yaml() is None:
        msg = "manifests_built.py: PyYAML is not installed (pip3 install PyYAML==6.0.2)"
        if os.environ.get("AZ_REQUIRE") == "1":
            print("FAIL " + msg)
            return 1
        print("SKIP " + msg)
        return 0
    try:
        import tomllib  # noqa: F401
    except ImportError:
        msg = "manifests_built.py: needs Python 3.11 or later (tomllib)"
        if os.environ.get("AZ_REQUIRE") == "1":
            print("FAIL " + msg)
            return 1
        print("SKIP " + msg)
        return 0
    findings, listing = check(Path(args.root))
    if args.list:
        print("\n".join(listing))
    for fi in findings:
        print(fi)
    print(f"manifests_built: {len(listing)} manifests, {len(findings)} findings")
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
