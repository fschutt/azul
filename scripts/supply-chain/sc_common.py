"""
sc_common.py — shared plumbing for azul's supply-chain gates.

Three scripts sit on top of this module:

    scan_build_scripts.py   which crates may run code at BUILD time, pinned by digest
    env_guard.py            which environment variables that code may READ
    lockfile_guard.py       which crate VERSIONS may enter the tree at all

They all need the same four things, so they live here rather than being
copy-pasted three ways: a vendor-directory walker, a content digest, a
GitHub-Actions summary/annotation emitter, and a TOML *subset* reader.

WHY A HAND-WRITTEN TOML READER. `tomllib` is Python 3.11+. The GitHub runner
image for ubuntu-22.04 ships Python 3.10, and stock macOS ships 3.9 — so a
`import tomllib` at the top of a CI gate is a gate that does not run. The
existing `scripts/check_dep_justifications.py` made the same call for the same
reason. The policy files in this directory are therefore written in a
deliberately small, fully-documented TOML subset (see `read_toml_subset`), which
is still real TOML — `taplo`, editors and `tomllib` all parse these files
correctly. The subset is a constraint on what we WRITE, not on what is valid.
"""
from __future__ import annotations

import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from typing import Iterator

ROOT = Path(__file__).resolve().parents[2]

# --------------------------------------------------------------------------
# TOML subset reader
# --------------------------------------------------------------------------
#
# Supported, and nothing else:
#
#     # comment
#     [table]  |  [table."quoted.key"]  |  [a.b.c]
#     key = "string"          (with \" and \\ escapes)
#     key = true | false
#     key = 123
#     key = ["one", "two"]    (single-line array of strings)
#
# Anything else raises, loudly, naming the file and line — a policy file that
# silently half-parses is worse than one that fails to parse, because the half
# that vanished is the half that was gating something.

_TBL_RE = re.compile(r'^\[([^\]]+)\]\s*(?:#.*)?$')
_KV_RE = re.compile(r'^([A-Za-z0-9_.-]+)\s*=\s*(.+?)\s*$')
_STR_RE = re.compile(r'^"((?:[^"\\]|\\.)*)"\s*(?:#.*)?$')
_ARR_RE = re.compile(r'^\[\s*(.*?)\s*,?\s*\]\s*(?:#.*)?$')
_ARR_ITEM_RE = re.compile(r'"((?:[^"\\]|\\.)*)"')
_INT_RE = re.compile(r'^(-?\d+)\s*(?:#.*)?$')
_BOOL_RE = re.compile(r'^(true|false)\s*(?:#.*)?$')


def _unescape(s: str) -> str:
    return s.replace('\\"', '"').replace("\\\\", "\\").replace("\\n", "\n")


def _split_table_path(raw: str) -> list[str]:
    """`crate."serde_derive"` -> ['crate', 'serde_derive']; `a.b` -> ['a','b']."""
    parts, buf, in_q = [], "", False
    for ch in raw:
        if ch == '"':
            in_q = not in_q
        elif ch == "." and not in_q:
            parts.append(buf.strip())
            buf = ""
        else:
            buf += ch
    parts.append(buf.strip())
    return [p.strip('"') for p in parts if p.strip()]


def read_toml_subset(path: Path) -> dict:
    """Parse the documented TOML subset into nested dicts. Raises on anything
    outside the subset, naming file:line."""
    if not path.is_file():
        raise SystemExit(f"error: policy file not found: {path}")
    root: dict = {}
    cur = root
    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        m = _TBL_RE.match(line)
        if m:
            cur = root
            for part in _split_table_path(m.group(1)):
                cur = cur.setdefault(part, {})
            continue
        m = _KV_RE.match(line)
        if not m:
            raise SystemExit(f"{path}:{lineno}: not a key/value or table header: {raw!r}")
        key, val = m.group(1), m.group(2)
        if (sm := _STR_RE.match(val)):
            cur[key] = _unescape(sm.group(1))
        elif (bm := _BOOL_RE.match(val)):
            cur[key] = bm.group(1) == "true"
        elif (im := _INT_RE.match(val)):
            cur[key] = int(im.group(1))
        elif (am := _ARR_RE.match(val)):
            cur[key] = [_unescape(x) for x in _ARR_ITEM_RE.findall(am.group(1))]
        else:
            raise SystemExit(
                f"{path}:{lineno}: value outside the supported TOML subset "
                f"(string / bool / int / single-line string array): {val!r}"
            )
    return root


# --------------------------------------------------------------------------
# Vendor directory
# --------------------------------------------------------------------------

# The version is what follows the first `-1.2.3`: a name has no dot, but a version may hold a second one, as in `toml-0.9.12+spec-1.1.0`.
_VERSIONED_DIR_RE = re.compile(r'^(?P<name>[A-Za-z0-9_-]+?)-(?P<version>\d+\.\d+\.\d+(?:[-+].*)?)$')


class VendoredCrate:
    """One `name-version/` directory produced by `cargo vendor --versioned-dirs`."""

    __slots__ = ("name", "version", "path", "facts")

    def __init__(self, name: str, version: str, path: Path):
        self.name, self.version, self.path = name, version, path
        self.facts: dict | None = None

    @property
    def id(self) -> str:
        return f"{self.name} {self.version}"

    def __repr__(self) -> str:
        return f"<VendoredCrate {self.id}>"


def walk_vendor(vendor_dir: Path) -> list[VendoredCrate]:
    """Every crate in the vendor directory, sorted by name then version.

    The vendor directory — not `cargo metadata` — is the source of truth for
    these gates on purpose. `cargo metadata` resolves FEATURES, so a crate that
    only compiles under a feature nobody enabled today is absent from it; the
    lockfile (and therefore `cargo vendor`) contains it anyway, and a feature
    flip in a later commit is enough to start compiling its build script. The
    strictly larger set is the correct one to review.
    """
    if not vendor_dir.is_dir():
        raise SystemExit(
            f"error: vendor directory not found: {vendor_dir}\n"
            f"       run: cargo vendor --locked --versioned-dirs {vendor_dir}"
        )
    # Resolve ONCE, here, so every crate path downstream is absolute.
    # `_follow_includes` resolves the files it discovers, so with a relative
    # --vendor the two halves disagree and `p.relative_to(crate.path)` raises
    # `'/abs/vendor/x/build.rs' is not in the subpath of 'vendor/x'`. Local runs
    # passed an absolute path and never hit it; CI passes `--vendor vendor` and
    # died on the first crate. Resolving here fixes the digest, the capability
    # scan and the checksum verifier at once, and does not change any digest:
    # those hash paths RELATIVE to the crate root, which is unaffected.
    vendor_dir = vendor_dir.resolve()
    out = []
    for entry in sorted(vendor_dir.iterdir()):
        if not entry.is_dir() or entry.name.startswith("."):
            continue
        # `name-version@commit`: the same crate from a second commit (vendor.py)
        m = _VERSIONED_DIR_RE.match(entry.name.partition("@")[0])
        if m:
            out.append(VendoredCrate(m.group("name"), m.group("version"), entry))
        else:
            # Not `--versioned-dirs`, or a crate whose version isn't semver-ish.
            # Recover the version from the manifest rather than dropping it: a
            # crate silently skipped by a security scan is a hole in the scan.
            ver = "0.0.0-unknown"
            mani = entry / "Cargo.toml"
            if mani.is_file():
                vm = re.search(r'(?m)^\s*version\s*=\s*"([^"]+)"', mani.read_text(
                    encoding="utf-8", errors="replace"))
                if vm:
                    ver = vm.group(1)
            out.append(VendoredCrate(entry.name, ver, entry))
    if not out:
        raise SystemExit(f"error: {vendor_dir} holds no crate. A `cargo vendor` that failed leaves an empty folder: remove it and run it again")
    return out


def manifest_facts(crate: VendoredCrate) -> dict:
    """What cargo itself reads out of the vendored Cargo.toml:

        build       the files that run before the crate is compiled, [] when there is none
        proc_macro  whether the crate runs inside rustc
        lib         the first file of its library, None without one
        links       the native library that it says it links

    This was a text search once, and a crate could write its manifest so that the search saw no build script while cargo ran one: `"build" =
    "setup.rs"`, `package.build = "setup.rs"`, a `build = false` in a table that means something else before the real one, or
    `lib = { proc-macro = true }`. So cargo is asked, and a manifest that it cannot read stops the gate. Nothing of the crate runs for this."""
    if crate.facts is None:
        read_facts([crate])
    return crate.facts


def _cargo_program() -> str:
    """The cargo that `cargo` starts here. The `cargo` of rustup is a program that looks for it each time, which takes longer than the question."""
    if shutil.which("rustup"):
        found = subprocess.run(["rustup", "which", "cargo"], cwd=ROOT, capture_output=True, text=True)
        if found.returncode == 0:
            return found.stdout.strip()
    return "cargo"


def read_facts(crates: list[VendoredCrate]) -> list[VendoredCrate]:
    """Fills `facts` of every crate, several at a time (about 20 ms of cargo for each)."""
    cargo = _cargo_program()
    with tempfile.TemporaryDirectory(prefix="sc-facts-") as tmp:
        # cargo looks in the folders above a manifest for a workspace, and would find the one of this repository. A link in an empty folder has none above.
        def ask(numbered: tuple[int, VendoredCrate]) -> dict:
            number, crate = numbered
            link = Path(tmp) / str(number)
            link.symlink_to(crate.path.resolve(), target_is_directory=True)
            return _ask_cargo(cargo, crate, link)

        with ThreadPoolExecutor(max_workers=min(8, os.cpu_count() or 1)) as pool:
            for crate, facts in zip(crates, pool.map(ask, enumerate(crates))):
                crate.facts = facts
    return crates


def _ask_cargo(cargo: str, crate: VendoredCrate, folder: Path) -> dict:
    manifest = folder / "Cargo.toml"
    out = subprocess.run([cargo, "metadata", "--no-deps", "--offline", "--format-version=1", "--manifest-path", str(manifest)],
                         cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
    if out.returncode != 0:
        raise SystemExit(f"error: cargo cannot read the manifest of {crate.id} ({crate.path}), so nobody knows whether it has a build script:\n{out.stderr[-2000:]}")
    own = [p for p in json.loads(out.stdout)["packages"] if Path(p["manifest_path"]) == manifest]
    if len(own) != 1:
        raise SystemExit(f"error: cargo names no package for {crate.path}/Cargo.toml")
    facts = {"build": [], "proc_macro": False, "lib": None, "links": own[0].get("links")}
    for target in own[0]["targets"]:
        src = Path(os.path.normpath(crate.path / os.path.relpath(target["src_path"], folder)))
        if "custom-build" in target["kind"]:
            facts["build"].append(src)
        elif "proc-macro" in target["kind"]:
            facts["proc_macro"], facts["lib"] = True, src
        elif any(kind.endswith("lib") for kind in target["kind"]):
            facts["lib"] = src
    return facts


# `mod name;`, optionally preceded by `#[path = "..."]`, and `include!("...")`.
_LITERAL = r'(?:"(?:[^"\\]|\\.)*"|r(?P<fence>#*)".*?"(?P=fence))'
_MOD_RE = re.compile(
    r'(?:#\s*\[\s*path\s*=\s*"([^"]+)"\s*\]\s*)?'
    r'(?:pub(?:\s*\([^)]*\))?\s+)?mod\s+(?:r#)?([^\W\d]\w*)\s*;')
# `path = "..."` in any attribute: other attributes may stand between it and its `mod`, and `cfg_attr` may hold it
_PATH_RE = re.compile(r'#\s*\[[^\]"]*\bpath\s*=\s*(?P<text>' + _LITERAL + ')', re.S)
_INCLUDE_RE = re.compile(r'include(_str|_bytes)?\s*!\s*[(\[{]\s*(?P<text>' + _LITERAL + r')\s*,?\s*[)\]}]', re.S)
_ESCAPE_RE = re.compile(r'\\(?:x([0-9a-fA-F]{2})|u\{([0-9a-fA-F_]+)\}|\n\s*|(.))', re.S)


def _text_of(literal: str) -> str:
    """The text that a string literal of Rust stands for: `"\\x61.rs"` and `r#"a.rs"#` both name a.rs."""
    if literal.startswith("r"):
        return literal[1:].strip("#")[1:-1]
    def one(m: "re.Match[str]") -> str:
        number = m.group(1) or (m.group(2) or "").replace("_", "")
        if number:
            return chr(min(int(number, 16), 0x10FFFF))
        return {"n": "\n", "t": "\t", "r": "\r", "0": "\0", None: ""}.get(m.group(3), m.group(3))
    return _ESCAPE_RE.sub(one, literal[1:-1])


def _module_candidates(from_file: Path, path_attr: str | None, name: str) -> list[Path]:
    """Where rustc would look for `mod name;` declared inside `from_file`.

    Deliberately over-inclusive: every plausible resolution is offered and the
    caller keeps the ones that exist. Missing a file here means hashing less
    than what executes, which is the failure that matters; hashing one extra
    file that happens to exist costs nothing.
    """
    base = from_file.parent
    stem_dir = base if from_file.name in ("build.rs", "mod.rs", "main.rs", "lib.rs") \
        else base / from_file.stem
    if path_attr:
        return [base / path_attr, stem_dir / path_attr]
    return [base / f"{name}.rs", base / name / "mod.rs",
            stem_dir / f"{name}.rs", stem_dir / name / "mod.rs"]


def _follow_includes(crate_root: Path, seeds: list[Path], data: bool = True) -> tuple[list[Path], list[str]]:
    """Transitive closure of `mod`/`#[path]`/`include!` from the seed files.

    A build script that is one file today can become two in the next release —
    `libm` keeps `env::vars()` in a root-level `configure.rs`, `portable-atomic`
    pulls in `src/gen/build.rs` and `version.rs`. Without following the graph,
    a digest over `build.rs` alone pins the door and leaves the window open, and
    a capability scan reports "no environment access" for a crate that sweeps
    the whole environment one `mod` declaration away.

    Returns (files, escapes) where `escapes` names any reference resolving
    OUTSIDE the crate directory — which a vendored crate has no legitimate
    reason to do, and which the caller should surface rather than silently drop.
    Without `data` the files of `include_str!` and `include_bytes!` are left out, which are no code.
    """
    seen: set[Path] = set()
    escapes: list[str] = []
    stack = list(seeds)
    while stack:
        f = stack.pop()
        try:
            f = f.resolve()
        except OSError:
            continue
        if f in seen or not f.is_file():
            continue
        seen.add(f)
        if f.suffix != ".rs":
            continue
        try:
            text = f.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        refs: list[Path] = []
        # As it is, and once more without its comments: `mod /* */ payload;` declares a module too.
        for source in (text, strip_comments(text)):
            for path_attr, name in _MOD_RE.findall(source):
                refs.extend(_module_candidates(f, path_attr or None, name))
            for m in _PATH_RE.finditer(source):
                refs.extend(_module_candidates(f, _text_of(m.group("text")), ""))
            for m in _INCLUDE_RE.finditer(source):
                if not data and m.group(1):
                    continue
                refs.append(f.parent / _text_of(m.group("text")))
        for r in refs:
            try:
                rr = r.resolve()
                if not rr.is_file():
                    continue
            except (OSError, ValueError):   # a text that is no path, for example one with a zero byte
                continue
            try:
                rr.relative_to(crate_root.resolve())
            except ValueError:
                escapes.append(str(r))
                continue
            stack.append(rr)
    return sorted(seen), sorted(set(escapes))


def _own_build_scripts(crate: VendoredCrate) -> list[Path]:
    """The build scripts of the manifest that are files of this crate. `build_script_escapes` names the others."""
    return [p for p in manifest_facts(crate)["build"] if p.is_file() and crate.path in p.parents]


def build_script_paths(crate: VendoredCrate) -> list[Path]:
    """Every file that runs at BUILD time for this crate, relative-sorted.

    That is the declared build script, a sibling `build/` module directory
    (clang-sys, openssl-sys, thiserror and rustversion all split their build
    script across one), AND the transitive closure of everything the script
    pulls in with `mod` / `#[path]` / `include!`. Hashing only `build.rs` would
    let a compromised release move the payload one file sideways and keep the
    pin green — which is not hypothetical: 16 of the 141 build scripts in
    azul's tree already span more than one file.
    """
    paths = _own_build_scripts(crate)
    if not paths:
        return []
    build_dir = crate.path / "build"
    if build_dir.is_dir():
        paths.extend(sorted(q for q in build_dir.rglob("*") if q.is_file()))
    followed, _escapes = _follow_includes(crate.path, paths)
    return sorted(set(paths) | set(followed))


def build_script_escapes(crate: VendoredCrate) -> list[str]:
    """References from build-time code that resolve outside the crate directory, and build scripts that the manifest names and that are not there."""
    seeds = _own_build_scripts(crate)
    return [str(p) for p in manifest_facts(crate)["build"] if p not in seeds] + _follow_includes(crate.path, seeds)[1]


def proc_macro_paths(crate: VendoredCrate) -> list[Path]:
    """Sources of a proc-macro crate — these run INSIDE rustc, with the same
    ambient authority a build script has and none of the visibility.

    All of `src/`, and — when the manifest's `[lib] path` lies outside it —
    that file and everything it pulls in with `mod` / `#[path]` / `include!`.
    `lazy-regex-proc_macros` keeps its macros in a root-level `mod.rs` and
    `document-features` in `lib.rs`: reading `src/` alone pinned NOTHING for
    them — `e3b0c442…`, the sha256 of empty input — so every later release
    would have re-pinned to that very digest, payload or not.
    """
    src = crate.path / "src"
    paths = set(src.rglob("*.rs")) if src.is_dir() else set()
    lib = manifest_facts(crate)["lib"]
    if lib is not None and lib.is_file() and src not in lib.parents:
        followed, _escapes = _follow_includes(crate.path, [lib])
        paths |= set(followed)
    # code beside src/ that a file in it takes in: `#[path = "../more.rs"] mod more;`
    followed, _escapes = _follow_includes(crate.path, sorted(paths), data=False)
    return sorted(paths | set(followed))


def digest_files(root: Path, paths: list[Path]) -> str:
    """sha256 over (relative path, content) pairs — order-independent, and
    sensitive to a file being ADDED or RENAMED, not just edited.

    Line endings are normalised to \\n so a crate that ships CRLF in one release
    and LF in the next does not read as a payload change. Nothing else is
    normalised: whitespace and comments are part of what was reviewed.
    """
    h = hashlib.sha256()
    for p in sorted(paths, key=lambda q: str(q.relative_to(root)).replace(os.sep, "/")):
        rel = str(p.relative_to(root)).replace(os.sep, "/")
        data = p.read_bytes().replace(b"\r\n", b"\n")
        h.update(rel.encode("utf-8"))
        h.update(b"\0")
        h.update(hashlib.sha256(data).digest())
    return h.hexdigest()


# --------------------------------------------------------------------------
# GitHub Actions output
# --------------------------------------------------------------------------

def summary(text: str) -> None:
    """Append markdown to the run Summary, when running under Actions."""
    dest = os.environ.get("GITHUB_STEP_SUMMARY")
    if dest:
        with open(dest, "a", encoding="utf-8") as fh:
            fh.write(text.rstrip("\n") + "\n")


def annotate(level: str, message: str) -> None:
    """`::error::`/`::warning::`/`::notice::` — surfaced on the run page.

    Newlines are encoded (%0A) because a raw newline TERMINATES a workflow
    command: a multi-line annotation printed naively loses everything after the
    first line, which on a security gate is the part naming the offender.
    """
    if os.environ.get("GITHUB_ACTIONS"):
        print(f"::{level}::" + message.replace("%", "%25")
              .replace("\r", "%0D").replace("\n", "%0A"))
    else:
        print(f"[{level.upper()}] {message}", file=sys.stderr)


def rel_to_repo(p: Path) -> str:
    try:
        return str(p.relative_to(Path.cwd()))
    except ValueError:
        return str(p)


# --------------------------------------------------------------------------
# Build-dependency closure
# --------------------------------------------------------------------------

def build_dependency_closure(metadata: dict) -> set[str]:
    """Names of every crate that is, transitively, a `[build-dependencies]` entry.

    These crates have no `build.rs` and are not proc macros, so a scan scoped to
    "build scripts and proc macros" never looks at them — yet their library code
    executes at build time with exactly the same authority, because a build
    script is a program and these are the libraries it links.

    This is not a theoretical hole. `built` 0.7.7 reaches azul as a build
    dependency of `turso_core`; it calls `env::vars_os()` over the whole
    environment and uses `git2::Repository::discover` to walk UPWARD out of the
    crate directory, baking the enclosing repository's branch, commit hash and
    dirty flag into the compiled artifact. `turso_core`'s own build.rs is twenty
    lines and does none of that.

    Takes parsed `cargo metadata --format-version=1` output. Walks the resolve
    graph from every edge whose `dep_kinds` contains `build`, then takes the
    full normal-dependency closure of each — a build dependency's own
    dependencies also run at build time.
    """
    resolve = metadata.get("resolve") or {}
    nodes = {n["id"]: n for n in resolve.get("nodes", [])}
    id_to_name = {p["id"]: p["name"] for p in metadata.get("packages", [])}

    seeds: set[str] = set()
    for node in nodes.values():
        for dep in node.get("deps", []):
            kinds = {k.get("kind") for k in dep.get("dep_kinds", [])}
            if "build" in kinds:
                seeds.add(dep["pkg"])

    closure: set[str] = set()
    stack = list(seeds)
    while stack:
        pid = stack.pop()
        if pid in closure:
            continue
        closure.add(pid)
        for dep in nodes.get(pid, {}).get("deps", []):
            if dep["pkg"] not in closure:
                stack.append(dep["pkg"])
    return {id_to_name[p] for p in closure if p in id_to_name}


# The storage server (iso/, its fuzz crate and its Workers) and AzCtl, which links it, are judged by their own policy: a crate that may run
# a build script for azul's fonts says nothing about a server. Its files are in iso/scripts/supply-chain, iso/deny.toml and iso/supply-chain;
# iso/scripts/supply-chain/run_all.sh runs them, and each job that reads the tracked locks runs it too.
OWN_GATES = ("iso", "apps/azctl")


def tracked_locks(root: Path = ROOT) -> list[Path]:
    """Every Cargo.lock that git tracks, as a path from the repository root, the root lock first; without the
    locks of [`OWN_GATES`], which iso/scripts/supply-chain/run_all.sh judges.

    A crate with a lock of its own (libs/localai-candle: the runtime library of the on-device AI, which
    the demo apps ship) is gated by tracking that lock, and by nothing else: `.gitignore` ignores every `*.lock`
    but the ones it names, and a lock that git ignores is a build against whatever crates.io offers that day.
    Without git the root lock is the only one."""
    try:
        out = subprocess.run(["git", "ls-files", "-z", "--", "Cargo.lock", "*/Cargo.lock"], cwd=root,
                             capture_output=True, text=True, check=True).stdout
    except (OSError, subprocess.CalledProcessError):
        return [Path("Cargo.lock")]
    found = [Path(p) for p in out.split("\0") if p and not p.startswith(tuple(f"{d}/" for d in OWN_GATES))]
    found.sort(key=lambda p: (len(p.parts), str(p)))
    return found or [Path("Cargo.lock")]


def merge_metadata(docs: list[dict]) -> dict:
    """Several `cargo metadata` documents (one per workspace) as one: the packages and the resolve nodes of all.
    A registry crate has the same id in every workspace, so the dependency walks see one graph. A crate that two
    workspaces build with other features has the dependencies of both."""
    packages: dict[str, dict] = {}
    nodes: dict[str, dict] = {}
    for doc in docs:
        for pkg in doc.get("packages", []):
            packages.setdefault(pkg["id"], pkg)
        for node in (doc.get("resolve") or {}).get("nodes", []):
            have = nodes.setdefault(node["id"], {**node, "deps": []})
            known = {(d["pkg"], tuple(sorted(str(k.get("kind")) for k in d.get("dep_kinds", [])))) for d in have["deps"]}
            for dep in node.get("deps", []):
                key = (dep["pkg"], tuple(sorted(str(k.get("kind")) for k in dep.get("dep_kinds", []))))
                if key not in known:
                    known.add(key)
                    have["deps"].append(dep)
    return {"packages": list(packages.values()), "resolve": {"nodes": list(nodes.values())}}


def load_metadata(paths: "Path | list[Path] | None" = None) -> dict:
    """`cargo metadata` output of every workspace that has a tracked lock: from the files given, else by invoking
    cargo for the manifest next to each tracked Cargo.lock."""
    if isinstance(paths, Path):
        paths = [paths]
    files = [p for p in (paths or []) if p.is_file()]
    if files:
        return merge_metadata([json.loads(p.read_text(encoding="utf-8")) for p in files])
    docs = []
    for lock in tracked_locks():
        manifest = lock.parent / "Cargo.toml"
        out = subprocess.run(
            ["cargo", "metadata", "--format-version=1", "--locked", "--all-features", "--manifest-path", str(manifest)],
            cwd=ROOT, capture_output=True, text=True)
        if out.returncode != 0:
            raise SystemExit(f"error: cargo metadata failed for {manifest}:\n{out.stderr[-2000:]}")
        docs.append(json.loads(out.stdout))
    return merge_metadata(docs)


# --------------------------------------------------------------------------
# Source normalisation
# --------------------------------------------------------------------------

# Comments and strings have to be read together: `"https://x"` holds no comment, and `// "` opens no string. One of these three characters begins each.
_TOKEN_BEGIN = re.compile(r"""[/"']""")
_BLOCK_EDGE = re.compile(r'/\*|\*/')
_RUST_STRING = re.compile(r'"(?:[^"\\]|\\.)*"', re.S)
_RUST_CHAR = re.compile(r"'(?:[^'\\\n]|\\(?:u\{[0-9a-fA-F_]*\}|x[0-9a-fA-F]{2}|[^\n]))'")
_RUST_RAW = re.compile(r'(?<!\w)[bc]?r(#*)\Z')
_C_LINE = re.compile(r'//(?:\\\r?\n|[^\n])*')
_C_STRING = re.compile(r'"(?:[^"\\\n]|\\.)*"', re.S)
_C_CHAR = re.compile(r"'(?:[^'\\\n]|\\.)+'", re.S)
_C_RAW = re.compile(r'R"([^()\\\s]{0,16})\(')


def _tokens(text: str, rust: bool) -> "Iterator[tuple[str, int, int]]":
    """(kind, start, end) of every comment, string and character. What has no end stays code, so that a scan sees it."""
    at = 0
    while (begin := _TOKEN_BEGIN.search(text, at)):
        start, at = begin.start(), begin.end()
        kind, end = _token(text, start, rust)
        if end > start:
            yield kind, start, end
            at = end


def _token(text: str, start: int, rust: bool) -> tuple[str, int]:
    """The token that begins at `start`, and its end. The end is `start` when none begins there: a division, a lifetime, a string without an end."""
    if text[start] == "/":
        if text.startswith("//", start):
            if not rust:
                return "comment", _C_LINE.match(text, start).end()
            end = text.find("\n", start)
            return "comment", len(text) if end < 0 else end
        if text.startswith("/*", start):
            depth = 0
            for edge in _BLOCK_EDGE.finditer(text, start):
                if edge.group() == "*/":
                    depth -= 1
                elif rust or depth == 0:    # the comments of Rust nest, the ones of C do not
                    depth += 1
                if depth == 0:
                    return "comment", edge.end()
        return "", start
    if text[start] == "'":
        m = (_RUST_CHAR if rust else _C_CHAR).match(text, start)
        return "char", m.end() if m else start
    if rust and (raw := _RUST_RAW.search(text, max(0, start - 260), start)):    # rustc allows 255 signs
        fence = '"' + raw.group(1)
        end = text.find(fence, start + 1)
        return "string", start if end < 0 else end + len(fence)
    if not rust and start and (raw := _C_RAW.match(text, start - 1)):
        fence = f'){raw.group(1)}"'
        end = text.find(fence, start + 1)
        return "string", start if end < 0 else end + len(fence)
    m = (_RUST_STRING if rust else _C_STRING).match(text, start)
    return "string", m.end() if m else start


def _blank(text: str) -> str:
    return re.sub(r'[^\n]', " ", text)


def strip_comments(text: str, rust: bool = True) -> str:
    """The text with spaces in the place of its comments: every other character stays where it was."""
    out, last = [], 0
    for kind, start, end in _tokens(text, rust):
        if kind == "comment":
            out += [text[last:start], _blank(text[start:end])]
            last = end
    return "".join(out) + text[last:]


def _only_code(text: str) -> str:
    """The same for the strings and characters: a brace that is left is a brace of the program."""
    out, last = [], 0
    for kind, start, end in _tokens(text, True):
        if kind in ("comment", "string", "char"):
            out += [text[last:start], _blank(text[start:end])]
            last = end
    return "".join(out) + text[last:]


# The attributes under which rustc compiles an item for `--test` only. `cfg(not(test))`, `cfg(any(test, unix))` and `cfg_attr(test, …)` are not among
# them: what stands under those is part of a normal build.
_TEST_ATTR_RE = re.compile(
    r'#\s*\[\s*(?:test|bench|(?:tokio|async_std)\s*::\s*test|cfg\s*\(\s*(?:test|all\s*\(\s*test\s*(?:,[^()]*)?\))\s*\))\s*\]')
_ATTR_RE = re.compile(r'\s*#\s*\[')
_ITEM_RE = re.compile(r'\s*(?:pub\b\s*(?:\([^)]*\)\s*)?)?(?:fn|mod|impl|struct|enum|union|trait|use|const|static|type|unsafe|async|extern|macro_rules|let)\b')
_CLOSED_BY = {"(": ")", "[": "]", "{": "}"}


def _closing(code: str, start: int) -> int:
    """The index after the bracket that closes the one at `start`."""
    open_ = []
    for i in range(start, len(code)):
        c = code[i]
        if c in _CLOSED_BY:
            open_.append(_CLOSED_BY[c])
        elif c in ")]}":
            if c != open_.pop():
                return start
            if not open_:
                return i + 1
    return start


def _end_of_item(code: str, start: int) -> int:
    """From just past an attribute to the end of the one thing it applies to. In doubt the end is early: then more is read, never less."""
    while (m := _ATTR_RE.match(code, start)):
        end = _closing(code, m.end() - 1)
        if end == m.end() - 1:
            return start
        start = end
    item = _ITEM_RE.match(code, start) is not None
    i = start
    while i < len(code):
        c = code[i]
        if c in "([":
            end = _closing(code, i)
            if end == i:
                return start
            i = end
            continue
        if c == "{":
            end = _closing(code, i)
            return start if end == i else end
        if c == ";":
            return i + 1
        if c in ")]}" or (c == "," and not item):   # a field, a variant or an argument
            return i
        i += 1
    return start


def strip_test_items(text: str) -> str:
    """Remove `#[test]` / `#[cfg(test)]` items.

    Test code is not build-time code: rustc only compiles these items under
    `--test`, so a `cargo build` never runs them. Leaving them in makes the
    scanners report reads that cannot happen — `security-framework`'s
    `authorization.rs` reads `PASSWORD` and `USER` in three `#[test]` functions
    and one test helper, which is a hard failure on a credential-shaped name
    for code that is never compiled into anything azul builds.

    Skipping them is safe in the other direction too: a payload hidden behind
    `#[cfg(test)]` genuinely does not execute during a dependency's build.
    What is skipped is that one item and no character after it: the brackets are
    counted in the code without its strings, characters and comments.
    """
    if not _TEST_ATTR_RE.search(text):
        return text
    code = _only_code(text)
    out, last = [], 0
    for m in _TEST_ATTR_RE.finditer(code):
        if m.start() < last:
            continue
        end = _end_of_item(code, m.end())
        out.append(text[last:m.start()])
        last = end
    out.append(text[last:])
    return "".join(out)


def normalise_source(text: str, suffix: str = ".rs") -> str:
    """What runs at build time of a file with this ending: without comments, and in Rust without test items. A file of another language (a script in
    Python or for a shell) is given back as it is."""
    if suffix == ".rs":
        return strip_test_items(strip_comments(text))
    return strip_comments(text, rust=False) if suffix in C_SUFFIXES else text


C_SUFFIXES = {".c", ".h", ".cc", ".cpp", ".cxx", ".hpp", ".m", ".mm"}
