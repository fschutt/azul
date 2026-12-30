#!/usr/bin/env python3
"""lints.py - the compiler is the sweep (ARCH29 section 9.4 A7 and A8; plan item ARCH30-2).

    python3 scripts/lints.py                     run every crate of CRATES and compare the counts with lints/baseline.tsv
    python3 scripts/lints.py --crate azinit      only that crate (repeatable)
    python3 scripts/lints.py --sites             print every site (file:line), not only the counts
    python3 scripts/lints.py --write-baseline    lower the rows of the crates that ran; it never raises or adds one
    python3 scripts/lints.py --allow-new CRATE   the crate's rows may be new: with --write-baseline they are SET to the counts of this
                                                 run (how a crate enters the table, one run at a time), and the committed baseline
                                                 is not asked about them. ONLY for a crate that has no row at the reference (the newest
                                                 gates-green-* tag that holds the file, else HEAD): a crate that has rows is never
                                                 raised by a flag, and the flag for one is refused (repeatable; say why in the commit
                                                 that makes the rows)
    python3 scripts/lints.py --ratchet           no cargo: the baseline of the work tree against the committed one (a row that rose, a
                                                 row that is new, an --allow-new that is refused) and which reference was used
    python3 scripts/lints.py --self-test         plant a violation of every entry in a scratch crate (no repository file)
    python3 scripts/lints.py --jobs N            cargo's -j (default 2)
    python3 scripts/lints.py --azul DIR          the azul checkout (default $AZUL_DIR, else this one)

`ci-local.sh --lints [--self-test]` calls this. Exit 0: every crate ran and none is above its baseline; 1: a regression, a
stale #[expect], a config entry that names nothing, a crate that did not build, a raised baseline, a failed self-test;
2: usage; 3: nothing failed but a crate could not run (no azul checkout): never "ok".

WHAT IT RUNS. Per crate of CRATES (the four iso crates; the six azul crates of AZUL_CRATES_PENDING have no baseline rows - a run
would fail them at their first site, red by construction - and join with the lane that sweeps them, ARCH30-3C): `cargo clippy -p
<crate> --all-targets --no-deps -- -A clippy::all -W clippy::disallowed_methods -W clippy::todo -W clippy::unimplemented -W
unfulfilled_lint_expectations` with CLIPPY_CONF_DIR set to iso/lints, the one strict config of the repository (the raw file
verbs in it count for an azul crate only: AZUL_ONLY): `-A clippy::all` first, so the 600 old findings of other lints (azul-storage) and
the 1,000 of the kit do not matter, and ONLY the lints this sweep owns are on. The entries are `disallowed-methods` in
lints/clippy.toml: `Path::exists` / `is_file` / `is_dir` / `is_symlink` (a failed stat reads as false), the raw `fs` verbs the
durable gate needles for, `UnixSecs::on` (a time re-stamped with another clock), plus `todo!` and `unimplemented!`. It is a
SEPARATE config read only through CLIPPY_CONF_DIR: `cargo clippy -D warnings` of every lane and of ci-local never sees it.

WHY `-W` AND NOT `-D`. The end state is `-D clippy::disallowed_methods -D clippy::todo -D clippy::unimplemented -D
unfulfilled_lint_expectations` (the self-test runs that line too). While the old sites stand, a denied lint is an error that
fails the crate's lib unit, and cargo then never checks the bins and tests that depend on it: the count would be a lie. So it
counts with `-W` and this script denies: a crate whose count is above its row of lints/baseline.tsv fails (a clean crate
fails at its first site), and a stale `#[expect]` of a sweep lint fails at any count. Sites under `#[expect(.., reason =
"<register id>")` are not counted (clippy does not report a fulfilled expectation); an `#[allow(clippy::disallowed_methods)]`
(five in iso today, one of them the inner attribute of azctl's testing harness) hides its scope from the sweep: that is
ARCH30-3's to convert.

THE BASELINE (lints/baseline.tsv): rows `crate<TAB>entry<TAB>all<TAB>prod`; `all` counts every target (tests included), `prod`
the lib and bin targets. A row that is absent is 0. It only falls: a count above a row fails the run, a count below one is
a note (a finding under GATE_SLACK=fail, which `ci-local.sh --tests` AND `--lints` set: a fixed site must not pay for a new one
while its row stays) that names `--write-baseline`, and the baseline of the work tree may not rise above the committed one (the
newest gates-green-* tag that holds the file, else HEAD - and the run SAYS which, and why not a tag): a hand-raised row is the
loophole this closes, as gates_ratchet.py closes it for the source gates. `--ratchet` is that comparison alone, with no cargo, and
`ci-local.sh --tests` runs it beside gates_ratchet.py. `--allow-new CRATE` is for a crate that has NO row at the reference: it
cannot raise a crate that has rows.

THE SELF-TEST plants, in a scratch crate in a temporary directory (never inside a repository; path stubs stand for reqwest,
tokio and azlin-proto), a function that calls each entry (it must fail with the lint named), the same function under
`#[expect(clippy::disallowed_methods, reason = "X")]` (it must pass) and an `#[expect]` with nothing under it (it must fail
with `unfulfilled_lint_expectations`), through the same CLIPPY_CONF_DIR and both the counting line and the `-D` line. An entry
of a config that has no case here fails it, so a new entry cannot be added without its planted violation. A last case
(`selftest_test_allow`) plants the one allowance of the test targets (ARCH30-3: `#![cfg_attr(test, allow(clippy::disallowed_methods,
..))]` at the root of a crate's unit tests): a production function and a unit test both stat a path, and only the production call may
be reported, under the counting line and under the -D line (which fails on it); the same crate without the attribute reports both.

WHAT IT CANNOT SEE. Code that is not compiled by this run: `cfg(target_os = "linux")` on a Mac (azinit's init/ and the Linux-only
volume code), `cfg(feature = ..)` code of a feature the crate's row of CRATES does not enable, doctests. A scope under an
`#[allow(clippy::disallowed_methods)]` (the five that exist, and `ctl/testing/mod.rs`'s inner attribute over the whole harness).
A local wrapper that returns a bool (`fn is_file(&self, p: &Path) -> bool`): it is found once, at its inner call, and its callers
are not. `unwrap_or(false)` on `try_exists()` and `.metadata().is_ok()`: no std path says what they do with an error.

Only the standard library; Python 3.11 (tomllib).
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, Iterable, List, Optional, Sequence, Set, Tuple

HERE = Path(__file__).resolve().parent
ISO = HERE.parent  # iso/: the cargo workspace of the backend
ROOT = ISO.parent  # the azul checkout
BASELINE = ISO / "lints" / "baseline.tsv"
BASELINE_REL = "iso/lints/baseline.tsv"
HEADER = "crate\tentry\tall\tprod"

DISALLOWED = "clippy::disallowed_methods"
SWEEP_LINTS = ("clippy::todo", "clippy::unimplemented")
UNFULFILLED = "unfulfilled_lint_expectations"
# the lints whose #[expect] this sweep judges (an #[expect] of another lint is not its business)
SWEEP_NAMES = {DISALLOWED, *SWEEP_LINTS}
# the units whose code ships (a lib, a bin, a build script) when they are not a test build
PRODUCTION_KINDS = {"lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro", "bin", "custom-build"}

ALLOW_ALL = ["-A", "clippy::all"]
COUNTING = ALLOW_ALL + ["-W", DISALLOWED, "-W", "clippy::todo", "-W", "clippy::unimplemented", "-W", UNFULFILLED]
DENYING = ALLOW_ALL + ["-D", DISALLOWED, "-D", "clippy::todo", "-D", "clippy::unimplemented", "-D", UNFULFILLED]


@dataclass(frozen=True)
class Crate:
    name: str  # the baseline's key: the directory name
    repo: str  # "iso" or "azul": whose cargo workspace, whose lints directory, whose toolchain
    package: str  # `cargo clippy -p`
    path: str  # the crate's directory below its workspace root
    features: Tuple[str, ...] = ()


# The crates that hold data paths and have rows in lints/baseline.tsv (ARCH30-2). The features are the ones the lanes check them
# with, so the dependencies are the build artifacts that already exist, and the code behind `dev` is code the sweep sees.
CRATES: Tuple[Crate, ...] = (
    Crate("azlin-proto", "iso", "azlin-proto", "crates/azlin-proto"),
    Crate("azlin-token", "iso", "azlin-token", "crates/azlin-token"),
    Crate("azinit", "iso", "azinit", "crates/azinit", ("dev",)),
    Crate("azctl", "iso", "azctl", "crates/azctl", ("dev", "native-test")),
)
# The six azul crates of the sweep (ARCH30-2) are NOT in CRATES (X-DELTA-STRUCT4-9): the baseline has no row for them, a row that is
# absent is 0, so a run failed each of them at its first site - red by construction for six of ten crates, or run by nobody. They
# join CRATES in the commit of the lane that has swept them (ARCH30-3C), with one row set per crate made by
# `--write-baseline --allow-new <crate>` (the commit says why). The machinery for them stays: `Crate.repo == "azul"`, `--azul`,
# AZUL_ONLY and the planted cases of its entries.
AZUL_CRATES_PENDING: Tuple[Crate, ...] = (
    Crate("azul-storage", "azul", "azlin-storage", "libs/storage", ("encryption",)),
    Crate("azcloud-kit", "azul", "azlin-cloud-kit", "libs/cloud-kit", ("encryption", "state-db")),
    Crate("azul-drive", "azul", "azlin-drive", "apps/drive"),
    Crate("azul-bridge", "azul", "azlin-bridge", "apps/bridge"),
    Crate("azul-mail", "azul", "azlin-mail", "apps/mail"),
    Crate("azul-mail-core", "azul", "azlin-mail-core", "libs/mail-core"),
)
CRATE_NAMES = [c.name for c in CRATES]

# Entries of lints/clippy.toml that are a rule of the azul crates (`azul_storage::durable` puts a file in place) and none of the iso
# crates, which have their own steps for it: a site of one in an iso crate is not counted.
AZUL_ONLY = {
    "std::fs::rename",
    "std::fs::copy",
    "std::fs::write",
    "std::fs::File::create",
    "std::fs::OpenOptions::create",
    "std::fs::OpenOptions::create_new",
}


class Broken(Exception):
    """The run cannot be judged (cargo failed, a file is malformed): exit 1 with the message."""


# ---- what a diagnostic says -----------------------------------------------------------------------------------------


@dataclass(frozen=True, order=True)
class Site:
    file: str
    line: int
    col: int

    def __str__(self) -> str:
        return f"{self.file}:{self.line}:{self.col}"


@dataclass
class Findings:
    sites: Dict[str, Set[Site]] = field(default_factory=dict)  # entry -> where it was found
    stale: List[Tuple[Site, str]] = field(default_factory=list)  # an #[expect] of a sweep lint that nothing fulfils
    other_stale: List[Tuple[Site, str]] = field(default_factory=list)  # one of another lint: noted, not judged
    invalid: List[str] = field(default_factory=list)  # a config entry that names nothing
    broken: List[str] = field(default_factory=list)  # an error that is not one of the sweep's
    plain: List[str] = field(default_factory=list)  # the last non-JSON lines (cargo's own words)
    # The part of `sites` that a lib, bin or build-script unit reported. At `-j 1` units run one after the other and cargo prints a
    # unit's diagnostics before its `compiler-artifact` line (which says whether it was a test build), so the order tells the
    # production sites from the test-only ones without a second cargo; at `-j N` units interleave and it does not.
    prod: Dict[str, Set[Site]] = field(default_factory=dict)
    pending: List[Tuple[str, Site]] = field(default_factory=list)  # reported since the last artifact line of this crate
    units: int = 0  # the artifact lines of this crate the stream had

    def count(self, entry: str) -> int:
        return len(self.sites.get(entry, ()))


def span_text(span: Optional[dict]) -> str:
    """The source text a span highlights (the lint's name inside `#[expect(..)]`)."""
    if not span:
        return ""
    t = (span.get("text") or [{}])[0]
    return (t.get("text") or "")[(t.get("highlight_start") or 1) - 1 : (t.get("highlight_end") or 1) - 1]


def entry_of(code: Optional[str], message: str) -> Optional[str]:
    """The baseline key of a sweep diagnostic: the disallowed path, or the lint's own name."""
    if code in SWEEP_LINTS:
        return code
    if code == DISALLOWED:
        m = re.match(r"use of a disallowed method `([^`]+)`", message)
        return m.group(1) if m else f"{DISALLOWED} (unparsed)"
    return None


def absorb(f: Findings, line: str, manifest: str) -> None:
    """One output line of `cargo clippy --message-format=json` into `f`: only what the crate at `manifest` says."""
    line = line.rstrip("\n")
    try:
        m = json.loads(line)
    except ValueError:
        if line.strip():
            f.plain = (f.plain + [line])[-40:]
        return
    if not isinstance(m, dict) or m.get("reason") not in ("compiler-message", "compiler-artifact"):
        return
    if m.get("manifest_path") is not None and os.path.realpath(m["manifest_path"]) != manifest:
        return  # a path dependency of the workspace built beside it
    if m["reason"] == "compiler-artifact":
        kinds = set((m.get("target") or {}).get("kind") or [])
        if kinds & PRODUCTION_KINDS and not (m.get("profile") or {}).get("test"):
            for entry, site in f.pending:
                f.prod.setdefault(entry, set()).add(site)
        f.pending.clear()
        f.units += 1
        return
    d = m.get("message") or {}
    level, msg = d.get("level"), d.get("message") or ""
    code = (d.get("code") or {}).get("code")
    spans = d.get("spans") or []
    prim = next((s for s in spans if s.get("is_primary")), spans[0] if spans else None)
    where = Site(prim["file_name"], prim["line_start"], prim["column_start"]) if prim else Site("?", 0, 0)
    entry = entry_of(code, msg)
    if entry is not None:
        f.sites.setdefault(entry, set()).add(where)
        f.pending.append((entry, where))
    elif code == UNFULFILLED:
        lint = span_text(prim).replace("-", "_")
        (f.stale if lint in SWEEP_NAMES else f.other_stale).append((where, lint))
    elif code is None and level == "warning" and "does not refer to a reachable" in msg:
        f.invalid.append(msg)
    elif level == "error":
        f.broken.append(f"{where}: {msg}")


# ---- the baseline -----------------------------------------------------------------------------------------------------

Row = Tuple[int, int]  # (all, prod)
Baseline = Dict[Tuple[str, str], Row]


def parse_baseline(text: str) -> Baseline:
    """Rows `crate<TAB>entry<TAB>all<TAB>prod` after the header; `#` comment lines; no blank line, no row twice."""
    rows: Baseline = {}
    header = False
    for no, line in enumerate(text.splitlines(), 1):
        if line.startswith("#"):
            continue
        if not header:
            if line != HEADER:
                raise Broken(f"{BASELINE_REL}:{no}: the first line after the comments must be the header {HEADER!r}")
            header = True
            continue
        cells = line.split("\t")
        if len(cells) != 4 or not all(cells):
            raise Broken(f"{BASELINE_REL}:{no}: a row is crate, entry, all, prod separated by tabs: {line!r}")
        crate, entry, a, p = cells
        if crate not in CRATE_NAMES:
            raise Broken(f"{BASELINE_REL}:{no}: {crate!r} is no crate of scripts/lints.py CRATES")
        if not re.fullmatch(r"[1-9][0-9]*", a) or not re.fullmatch(r"0|[1-9][0-9]*", p):
            raise Broken(f"{BASELINE_REL}:{no}: `all` is a positive decimal and `prod` a decimal, no sign, no leading zero: {line!r}")
        if int(p) > int(a):
            raise Broken(f"{BASELINE_REL}:{no}: prod {p} is above all {a}: prod is the lib and bin part of all")
        if (crate, entry) in rows:
            raise Broken(f"{BASELINE_REL}:{no}: the row {crate} {entry} is there twice")
        rows[(crate, entry)] = (int(a), int(p))
    if not header and text.strip():
        raise Broken(f"{BASELINE_REL}: no header line {HEADER!r}")
    return rows


HOST = sys.platform  # darwin, linux, win32: azinit's init/ is cfg(target_os = "linux"), the keychain code is cfg(target_os = "macos")


def baseline_host(text: str) -> Optional[str]:
    """The platform the baseline was counted on (its `# host: <platform>` comment), if it says."""
    for line in text.splitlines():
        if line.startswith("# host: "):
            return line[len("# host: ") :].strip()
    return None


PREAMBLE = (
    "# What the compiler's sweep finds today (ARCH30-2; iso/scripts/lints.py, `ci-local.sh --lints`). `all` counts every target\n"
    "# (tests included), `prod` the lib and bin targets; a row that is absent is 0. It only falls: a count above a row fails the\n"
    "# run, and the file may not rise above the committed one. Never edit a number up: fix or `#[expect(.., reason = \"<id>\")]` a\n"
    "# site and run `python3 scripts/lints.py --write-baseline`. ARCH30-3 drove every row of the four iso crates to zero (every\n"
    "# stat-family site is converted or carries its #[expect], and the entries are in iso/clippy.toml: any `cargo clippy -D\n"
    "# warnings` fails on a new one), so no row is left; a row appears only for a crate that enters the table (--allow-new).\n"
)


def render_baseline(rows: Baseline, host: str = HOST) -> str:
    order = {n: i for i, n in enumerate(CRATE_NAMES)}
    out = [PREAMBLE + f"# host: {host}\n" + HEADER]
    for (crate, entry), (a, p) in sorted(rows.items(), key=lambda kv: (order[kv[0][0]], kv[0][1])):
        if a > 0:
            out.append(f"{crate}\t{entry}\t{a}\t{p}")
    return "\n".join(out) + "\n"


@dataclass
class Verdict:
    regressions: List[str] = field(default_factory=list)
    lowerable: List[str] = field(default_factory=list)


def judge(crate: str, counts: Dict[str, Row], base: Baseline) -> Verdict:
    """The counts of one crate against its rows: above a row is a regression, below one is lowerable."""
    v = Verdict()
    entries = set(counts) | {e for (c, e) in base if c == crate}
    for entry in sorted(entries):
        a, p = counts.get(entry, (0, 0))
        ba, bp = base.get((crate, entry), (0, 0))
        if a > ba or p > bp:
            v.regressions.append(f"{crate}: {entry} is {a} (lib and bin {p}), the baseline says {ba} ({bp})")
        elif a < ba or p < bp:
            v.lowerable.append(f"{crate}: {entry} is {a} (lib and bin {p}), the baseline says {ba} ({bp})")
    return v


def may_enter(old: Optional[Baseline], crate: str) -> bool:
    """Whether `--allow-new` may stand for `crate`: only a crate that has NO row at the reference (X-DELTA-STRUCT4-8: the flag raised
    any crate, so a lane that added sites could write them into the table with it). With no reference there is nothing to raise."""
    return old is None or not any(c == crate for (c, _) in old)


def allow_new_problems(old: Optional[Baseline], allow_new: Iterable[str], ref: str) -> List[str]:
    """The `--allow-new` flags that are refused: one for a crate that has rows at the reference `ref`."""
    out = []
    for crate in sorted(set(allow_new)):
        if not may_enter(old, crate):
            rows = sum(1 for (c, _) in (old or {}) if c == crate)
            out.append(
                f"--allow-new {crate} is refused: {ref} already has {rows} row(s) for {crate}, and a crate that has rows is never raised by a flag "
                "(fix the sites, or lower the rows with --write-baseline); the flag is for a crate that enters the table"
            )
    return out


def raised_since(old: Baseline, new: Baseline, allow_new: Iterable[str] = ()) -> List[str]:
    """What the work tree's baseline raises above the committed one: a count above its row, a row that was not there. A crate named
    by `allow_new` is exempt only where the reference has no row of it ([`may_enter`]): the flag does not cover one that has rows."""
    allowed = {c for c in allow_new if may_enter(old, c)}
    out = []
    for (crate, entry), (a, p) in sorted(new.items()):
        if crate in allowed:
            continue
        before = old.get((crate, entry))
        if before is None:
            out.append(f"NEW ROW {crate} {entry} {a} {p}: the committed baseline has no such row (a baseline never gains a place)")
        elif a > before[0] or p > before[1]:
            out.append(f"ROSE {crate} {entry}: {before[0]} ({before[1]}) -> {a} ({p})")
    return out


def lowered(old: Baseline, counts: Dict[str, Dict[str, Row]], entering: Iterable[str] = ()) -> Baseline:
    """`old` with the rows of the crates in `counts` set to what the run found; refuses a rise or a row that is new, except
    for a crate that is `entering` the table (--allow-new)."""
    new = dict(old)
    enter = set(entering)
    for crate, per in counts.items():
        for key in [k for k in new if k[0] == crate]:
            del new[key]
        for entry, (a, p) in per.items():
            if a == 0:
                continue
            before = old.get((crate, entry), (0, 0))
            if crate not in enter and (a > before[0] or p > before[1]):
                raise Broken(f"{crate} {entry} is {a} ({p}) where the baseline says {before[0]} ({before[1]}): a baseline is never raised, fix the sites")
            new[(crate, entry)] = (a, p)
    return new


# ---- running cargo ----------------------------------------------------------------------------------------------------


def azul_dir(arg: Optional[str]) -> Path:
    return Path(arg or os.environ.get("AZUL_DIR") or ROOT).resolve()


def repo_dir(repo: str, azul: Path) -> Path:
    return ISO if repo == "iso" else azul


def lints_dir() -> Path:
    return ISO / "lints"


def toolchain_of(directory: Path) -> Optional[str]:
    """The channel the directory's rust-toolchain.toml pins (a scratch crate in a temporary directory has no such file)."""
    import tomllib

    for d in (directory, *directory.parents):
        f = d / "rust-toolchain.toml"
        if f.is_file():
            try:
                return tomllib.loads(f.read_text(encoding="utf-8")).get("toolchain", {}).get("channel")
            except (OSError, ValueError) as e:
                raise Broken(f"{f}: {e}")
    return None


def cargo_env(conf_dir: Path, toolchain: Optional[str] = None) -> Dict[str, str]:
    env = dict(os.environ)
    env["CLIPPY_CONF_DIR"] = str(conf_dir)
    env.setdefault("CARGO_INCREMENTAL", "0")
    if toolchain:
        env["RUSTUP_TOOLCHAIN"] = toolchain
    return env


def nice() -> List[str]:
    return ["nice", "-n", "10"] if shutil.which("nice") else []


def clippy_cmd(package: str, selection: Sequence[str], features: Sequence[str], jobs: int, levels: Sequence[str], extra: Sequence[str] = ()) -> List[str]:
    cmd = nice() + ["cargo", "clippy", "-p", package, *selection]
    if features:
        cmd += ["--features", ",".join(features)]
    return cmd + [*extra, "--no-deps", "--message-format=json", "-j", str(jobs), "--", *levels]


def run_clippy(cmd: Sequence[str], cwd: Path, env: Dict[str, str], manifest: Path) -> Tuple[Findings, int]:
    """Run one cargo and read its diagnostics as they come (stderr is merged: cargo's own lines are the non-JSON ones)."""
    f = Findings()
    want = os.path.realpath(manifest)
    with subprocess.Popen(list(cmd), cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace") as p:
        assert p.stdout is not None
        for line in p.stdout:
            absorb(f, line, want)
        return f, p.wait()


_KINDS: Dict[Path, Dict[str, Set[str]]] = {}


def target_kinds(directory: Path, env: Dict[str, str]) -> Dict[str, Set[str]]:
    """Package name -> the kinds of its targets (lib, bin, ...), from `cargo metadata --no-deps` (manifests only)."""
    if directory not in _KINDS:
        r = subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps", "--offline"], cwd=directory, env=env, capture_output=True, text=True)
        if r.returncode != 0:
            raise Broken(f"cargo metadata in {directory} failed: {r.stderr.strip()[-300:]}")
        kinds: Dict[str, Set[str]] = {}
        for pkg in json.loads(r.stdout)["packages"]:
            kinds[pkg["name"]] = {k for t in pkg["targets"] for k in t["kind"]}
        _KINDS[directory] = kinds
    return _KINDS[directory]


def production_selection(kinds: Set[str]) -> List[str]:
    sel = []
    if kinds & {"lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro"}:
        sel.append("--lib")
    if "bin" in kinds:
        sel.append("--bins")
    return sel


@dataclass
class Result:
    crate: Crate
    seconds: float
    all: Findings
    prod: Dict[str, Set[Site]] = field(default_factory=dict)
    error: Optional[str] = None
    how: str = ""  # where `prod` came from: the order of one cargo (-j 1) or a second one for the lib and bin targets

    def counts(self) -> Dict[str, Row]:
        skip = AZUL_ONLY if self.crate.repo == "iso" else set()
        return {e: (len(s), len(self.prod.get(e, ()))) for e, s in self.all.sites.items() if s and e not in skip}


def sweep(c: Crate, jobs: int, azul: Path) -> Result:
    """One crate: every target (the counts), and which of the sites ship (lib, bin, build script). At `-j 1` the order of one cargo's
    output says it; otherwise a second cargo runs the lib and bin targets alone (their units are fresh: cargo replays what it said)."""
    started = time.time()
    cwd = repo_dir(c.repo, azul)
    env = cargo_env(lints_dir())
    manifest = cwd / c.path / "Cargo.toml"
    every, rc = run_clippy(clippy_cmd(c.package, ["--all-targets"], c.features, jobs, COUNTING), cwd, env, manifest)
    if rc != 0 or every.broken:
        why = every.broken[:5] or every.plain[-8:] or [f"cargo exited with status {rc}"]
        return Result(c, time.time() - started, every, error="; ".join(why))
    if jobs == 1 and every.units > 0 and not every.pending:
        return Result(c, time.time() - started, every, every.prod, how="by the order of one cargo (-j 1)")
    kinds = target_kinds(cwd, env)
    if c.package not in kinds:
        raise Broken(f"cargo metadata in {cwd} knows no package {c.package!r} (scripts/lints.py CRATES)")
    selection = production_selection(kinds[c.package])
    prod = Findings()
    if selection:
        prod, rc2 = run_clippy(clippy_cmd(c.package, selection, c.features, jobs, COUNTING), cwd, env, manifest)
        if rc2 != 0 or prod.broken:
            return Result(c, time.time() - started, every, error="the lib and bin run failed: " + "; ".join(prod.broken[:3] or prod.plain[-5:]))
    return Result(c, time.time() - started, every, prod.sites, how="by a second cargo over the lib and bin targets")


# ---- the report -------------------------------------------------------------------------------------------------------


def show(r: Result, base: Baseline, sites: bool, init: bool = False, out=None) -> Tuple[Verdict, List[str]]:
    """Print one crate and return its verdict and the problems that fail it whatever the baseline says."""
    out = out or sys.stdout
    c = r.crate
    problems: List[str] = []
    counts = r.counts()
    v = judge(c.name, counts, base)
    print(f"\n== {c.name} ({c.repo}: cargo clippy -p {c.package} --all-targets{' --features ' + ','.join(c.features) if c.features else ''}; {r.seconds:.0f} s; lib and bin part {r.how})", file=out)
    entries = sorted(set(counts) | {e for (k, e) in base if k == c.name})
    for entry in entries:
        a, p = counts.get(entry, (0, 0))
        ba, bp = base.get((c.name, entry), (0, 0))
        mark = "above the baseline" if (a > ba or p > bp) else ("below the baseline" if (a < ba or p < bp) else "at the baseline")
        if init:
            print(f"  {entry:<44} {a:>4} (lib and bin {p:>3})", file=out)
        else:
            print(f"  {entry:<44} {a:>4} (lib and bin {p:>3})   baseline {ba:>4} ({bp:>3})   {mark}", file=out)
    if not entries:
        print("  clean: no site of any entry", file=out)
    for entry in entries:
        above = not init and any(m.startswith(f"{c.name}: {entry} ") for m in v.regressions)
        if sites or above:
            for s in sorted(r.all.sites.get(entry, ())):
                print(f"    {entry}  {c.repo}/{s}", file=out)
    for s, lint in r.all.stale:
        problems.append(f"{c.name}: {s}: an #[expect({lint})] that nothing fulfils (unfulfilled_lint_expectations): remove it, the site is converted")
    for m in r.all.invalid:
        problems.append(f"{c.name}: {m} (the entry of lints/clippy.toml names nothing: it enforces nothing)")
    for s, lint in r.all.other_stale:
        print(f"  note: {s}: an #[expect({lint})] of another lint nothing fulfils (not this sweep's)", file=out)
    return v, problems


# ---- the self-test ----------------------------------------------------------------------------------------------------


@dataclass(frozen=True)
class Case:
    code: str  # a function; {n} is its name; ONE line, so a diagnostic's line is the line of the function
    stub: Optional[str] = None  # a path dependency that stands for the crate the entry names
    lint: str = DISALLOWED  # the lint an #[expect] of this case names


STUBS: Dict[str, Tuple[str, str]] = {
    "reqwest": ("reqwest", "pub struct Client;\nimpl Client { pub fn new() -> Client { Client } }\npub struct Response;\nimpl Response {\n    pub fn bytes(self) -> u8 { 0 }\n    pub fn text(self) -> u8 { 0 }\n    pub fn json(self) -> u8 { 0 }\n}\n"),
    "tokio": ("tokio", "pub mod sync { pub mod mpsc { pub fn unbounded_channel() -> u8 { 0 } } }\n"),
    "azlin_proto": (
        "azlin-proto",
        "pub mod units {\n    use std::marker::PhantomData;\n    pub struct WorkerClock;\n    pub struct OperatorClock;\n"
        "    pub struct UnixSecs<C>(i64, PhantomData<C>);\n    impl<C> UnixSecs<C> {\n"
        "        pub const fn new(x: i64) -> UnixSecs<C> { UnixSecs(x, PhantomData) }\n"
        "        pub const fn get(self) -> i64 { self.0 }\n"
        "        pub const fn on<D>(self) -> UnixSecs<D> { UnixSecs(self.0, PhantomData) }\n    }\n}\n",
    ),
}

_PATH = "p: &std::path::Path"
CASES: Dict[str, Case] = {
    "std::path::Path::exists": Case("pub fn {n}(" + _PATH + ") -> bool { p.exists() }"),
    "std::path::Path::is_file": Case("pub fn {n}(" + _PATH + ") -> bool { p.is_file() }"),
    "std::path::Path::is_dir": Case("pub fn {n}(" + _PATH + ") -> bool { p.is_dir() }"),
    "std::path::Path::is_symlink": Case("pub fn {n}(" + _PATH + ") -> bool { p.is_symlink() }"),
    "std::fs::rename": Case("pub fn {n}(" + _PATH + ", q: &std::path::Path) { let _ = std::fs::rename(p, q); }"),
    "std::fs::copy": Case("pub fn {n}(" + _PATH + ", q: &std::path::Path) { let _ = std::fs::copy(p, q); }"),
    "std::fs::write": Case("pub fn {n}(" + _PATH + ") { let _ = std::fs::write(p, b\"x\"); }"),
    "std::fs::File::create": Case("pub fn {n}(" + _PATH + ") { let _ = std::fs::File::create(p); }"),
    "std::fs::OpenOptions::create": Case("pub fn {n}(" + _PATH + ") { let _ = std::fs::OpenOptions::new().write(true).create(true).open(p); }"),
    "std::fs::OpenOptions::create_new": Case("pub fn {n}(" + _PATH + ") { let _ = std::fs::OpenOptions::new().write(true).create_new(true).open(p); }"),
    "reqwest::Client::new": Case("pub fn {n}() { let _ = reqwest::Client::new(); }", stub="reqwest"),
    "reqwest::Response::bytes": Case("pub fn {n}(r: reqwest::Response) { let _ = r.bytes(); }", stub="reqwest"),
    "reqwest::Response::text": Case("pub fn {n}(r: reqwest::Response) { let _ = r.text(); }", stub="reqwest"),
    "reqwest::Response::json": Case("pub fn {n}(r: reqwest::Response) { let _ = r.json(); }", stub="reqwest"),
    "tokio::sync::mpsc::unbounded_channel": Case("pub fn {n}() { let _ = tokio::sync::mpsc::unbounded_channel(); }", stub="tokio"),
    "azlin_proto::units::UnixSecs::on": Case(
        "pub fn {n}(x: i64) -> i64 { azlin_proto::units::UnixSecs::<azlin_proto::units::WorkerClock>::new(x).on::<azlin_proto::units::OperatorClock>().get() }",
        stub="azlin_proto",
    ),
    # the two lints of the sweep that are no config entry
    "clippy::todo": Case("pub fn {n}() { todo!() }", lint="clippy::todo"),
    "clippy::unimplemented": Case("pub fn {n}() { unimplemented!() }", lint="clippy::unimplemented"),
}


def config_entries(conf_dir: Path) -> List[dict]:
    """The `disallowed-methods` of conf_dir/clippy.toml, each with its path and reason."""
    import tomllib

    try:
        doc = tomllib.loads((conf_dir / "clippy.toml").read_text(encoding="utf-8"))
    except (OSError, ValueError) as e:
        raise Broken(f"{conf_dir / 'clippy.toml'}: {e}")
    return list(doc.get("disallowed-methods", []))


def config_problems(conf_dir: Path) -> List[str]:
    """What is wrong with a config before any cargo runs: an entry with no reason, twice, or with no planted case."""
    problems = []
    seen: Set[str] = set()
    for e in config_entries(conf_dir):
        path = e.get("path", "")
        if not str(e.get("reason", "")).strip():
            problems.append(f"{conf_dir}/clippy.toml: the entry {path!r} says no reason")
        if path in seen:
            problems.append(f"{conf_dir}/clippy.toml: the entry {path!r} is there twice")
        seen.add(path)
        if path not in CASES:
            problems.append(f"{conf_dir}/clippy.toml: the entry {path!r} has no planted case in scripts/lints.py CASES (add one: an entry nobody planted a violation of enforces nothing you have seen)")
    return problems


@dataclass
class Scratch:
    source: str
    expected: Set[Tuple[int, str]]  # (line, entry or UNFULFILLED) when every case is planted
    stubs: Set[str]


def scratch_source(paths: Sequence[str], planted: bool) -> Scratch:
    """The scratch crate's lib.rs. `planted`: a violation, the same under #[expect], and a stale #[expect] per case; else only
    the excused ones (the crate that must pass)."""
    lines: List[str] = []
    expected: Set[Tuple[int, str]] = set()
    stubs: Set[str] = set()

    def add(text: str) -> int:
        lines.append(text)
        return len(lines)

    for i, path in enumerate(paths):
        case = CASES[path]
        if case.stub:
            stubs.add(case.stub)
        expect = f'#[expect({case.lint}, reason = "X-SELFTEST")]'
        add(f"// case {i}: {path}")
        if planted:
            expected.add((add(case.code.replace("{n}", f"violates_{i}")), path))
        add(expect)
        add(case.code.replace("{n}", f"excused_{i}"))
        if planted:
            add(expect)
            stale_attr = len(lines)
            add(f"pub fn stale_{i}() {{}}")
            expected.add((stale_attr, UNFULFILLED))
    return Scratch("\n".join(lines) + "\n", expected, stubs)


def write_scratch(directory: Path, name: str, scratch: Scratch) -> Path:
    crate = directory / name
    (crate / "src").mkdir(parents=True)
    deps = ""
    for stub in sorted(scratch.stubs):
        package, source = STUBS[stub]
        (directory / "stubs" / stub / "src").mkdir(parents=True, exist_ok=True)
        (directory / "stubs" / stub / "Cargo.toml").write_text(f'[package]\nname = "{package}"\nversion = "0.0.0"\nedition = "2021"\npublish = false\n', encoding="utf-8")
        (directory / "stubs" / stub / "src" / "lib.rs").write_text(source, encoding="utf-8")
        deps += f'{package} = {{ path = "../stubs/{stub}" }}\n'
    (crate / "Cargo.toml").write_text(f'[package]\nname = "{name}"\nversion = "0.0.0"\nedition = "2021"\npublish = false\n\n[dependencies]\n{deps}\n[workspace]\n', encoding="utf-8")
    (crate / "src" / "lib.rs").write_text(scratch.source, encoding="utf-8")
    return crate


def seen_lines(f: Findings) -> Set[Tuple[int, str]]:
    return {(s.line, e) for e, sites in f.sites.items() for s in sites} | {(s.line, UNFULFILLED) for s, _ in f.stale}


def selftest_config(label: str, conf_dir: Path, toolchain: Optional[str], out=None) -> List[str]:
    """Plant every entry of conf_dir/clippy.toml (and the two lints) in scratch crates and read what the sweep says."""
    out = out or sys.stdout
    problems = config_problems(conf_dir)
    if problems:
        return problems
    paths = [e["path"] for e in config_entries(conf_dir)] + list(SWEEP_LINTS)
    print(f"\n== self-test {label}: CLIPPY_CONF_DIR={conf_dir} (toolchain {toolchain or 'default'}), {len(paths)} cases", file=out)
    with tempfile.TemporaryDirectory(prefix="azlin-lints-selftest-") as tmp:
        base = Path(tmp)
        planted = scratch_source(paths, True)
        excused = scratch_source(paths, False)
        env = cargo_env(conf_dir, toolchain)
        env["CARGO_TARGET_DIR"] = str(base / "target")
        a = write_scratch(base, "planted", planted)
        b = write_scratch(base, "excused", excused)
        common = ["--offline"]

        def go(crate: Path, levels: Sequence[str]) -> Tuple[Findings, int]:
            cmd = clippy_cmd(crate.name, [], [], 1, levels, common)
            return run_clippy(cmd, crate, env, crate / "Cargo.toml")

        counted, rc_counted = go(a, COUNTING)  # the line the sweep runs
        denied, rc_denied = go(a, DENYING)  # the line the end state runs: it must FAIL, naming each lint
        clean, rc_clean = go(b, DENYING)  # the excused functions alone: it must PASS
    for name, f, rc, must_fail in (("counting line", counted, rc_counted, False), ("-D line", denied, rc_denied, True)):
        if f.broken or (rc != 0) != must_fail:
            problems.append(f"{label}: the planted crate under the {name} exited {rc} (expected {'a failure' if must_fail else 'success'}): {f.broken[:3] or f.plain[-6:]}")
        got, want = seen_lines(f), planted.expected
        for line, what in sorted(want - got):
            problems.append(f"{label}: {name}: line {line} must be reported as {what} and was not")
        for line, what in sorted(got - want):
            problems.append(f"{label}: {name}: line {line} is reported as {what} and must not be")
    if clean.broken or rc_clean != 0 or seen_lines(clean) or clean.invalid:
        problems.append(f"{label}: the crate with only #[expect]ed functions must pass the -D line and exited {rc_clean}: {sorted(seen_lines(clean))[:4]} {clean.broken[:2] or clean.plain[-4:]}")
    for f, name in ((counted, "counting line"), (denied, "-D line")):
        problems += [f"{label}: {name}: {m}" for m in f.invalid]
    if not problems:
        for p in paths:
            print(f"  [ok] {p}: a call fails with the lint named, under #[expect] it passes, a stale #[expect] fails with {UNFULFILLED}", file=out)
    return problems


TEST_ALLOW = '#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "a test asserts on the files it made: a failed stat fails the assertion"))]'


def test_allow_source(with_allow: bool) -> Scratch:
    """The scratch crate of the test-target allowance: a production function and a unit test that both stat a path. With the
    crate-level `cfg_attr(test, allow(..))` only the production call may be reported (it is compiled without cfg(test) by the lib
    unit); without it the unit test's call is a site too."""
    lines: List[str] = []
    expected: Set[Tuple[int, str]] = set()
    if with_allow:
        lines.append(TEST_ALLOW)
    lines.append("pub fn production(p: &std::path::Path) -> bool { p.exists() }")
    expected.add((len(lines), "std::path::Path::exists"))
    lines += ["#[cfg(test)]", "mod tests {", "    #[test]"]
    lines.append('    fn a_test() { assert!(std::path::Path::new(".").is_dir()); }')
    if not with_allow:
        expected.add((len(lines), "std::path::Path::is_dir"))
    lines.append("}")
    return Scratch("\n".join(lines) + "\n", expected, set())


def selftest_test_allow(conf_dir: Path, toolchain: Optional[str], out=None) -> List[str]:
    """The allowance of the test targets must not hide production code: the crate with the attribute reports its production call
    and not the unit test's (and fails the -D line on it); the crate without it reports both."""
    out = out or sys.stdout
    problems: List[str] = []
    print(f"\n== self-test of the test-target allowance: CLIPPY_CONF_DIR={conf_dir} (toolchain {toolchain or 'default'})", file=out)
    with tempfile.TemporaryDirectory(prefix="azlin-lints-testallow-") as tmp:
        base = Path(tmp)
        env = cargo_env(conf_dir, toolchain)
        env["CARGO_TARGET_DIR"] = str(base / "target")
        for name, with_allow in (("withallow", True), ("without", False)):
            scratch = test_allow_source(with_allow)
            crate = write_scratch(base, name, scratch)
            counted, rc = run_clippy(clippy_cmd(name, ["--all-targets"], [], 1, COUNTING, ["--offline"]), crate, env, crate / "Cargo.toml")
            if counted.broken or rc != 0:
                problems.append(f"test allowance {name}: the counting run exited {rc}: {counted.broken[:3] or counted.plain[-6:]}")
            got = seen_lines(counted)
            for line, what in sorted(scratch.expected - got):
                problems.append(f"test allowance {name}: line {line} must be reported as {what} and was not")
            for line, what in sorted(got - scratch.expected):
                problems.append(f"test allowance {name}: line {line} is reported as {what} and must not be")
            if with_allow:
                denied, rc_denied = run_clippy(clippy_cmd(name, ["--all-targets"], [], 1, DENYING, ["--offline"]), crate, env, crate / "Cargo.toml")
                if rc_denied == 0 or {(s.line, e) for e, ss in denied.sites.items() for s in ss} != scratch.expected:
                    problems.append(f"test allowance {name}: the -D line must fail on the production call alone (exited {rc_denied})")
    if not problems:
        print("  [ok] a production call is reported and fails the -D line under the crate-level test allowance; the unit test's call is not; without the attribute both are", file=out)
    return problems


def controls(toolchain: Optional[str], out=None) -> List[str]:
    """The self-test's own negative controls: it must FAIL on a case that plants nothing and on an entry that names nothing,
    else a green self-test would prove nothing."""
    import io

    out = out or sys.stdout
    problems: List[str] = []
    quiet = io.StringIO()
    # (1) the case of std::path::Path::is_dir calls is_file: the violation of is_dir is never planted
    saved = CASES["std::path::Path::is_dir"]
    CASES["std::path::Path::is_dir"] = Case("pub fn {n}(" + _PATH + ") -> bool { p.is_file() }")
    try:
        found = selftest_config("control 1", ISO / "lints", toolchain, quiet)
    finally:
        CASES["std::path::Path::is_dir"] = saved
    if not any("must be reported as std::path::Path::is_dir" in m for m in found):
        problems.append(f"control 1: a case that plants nothing was not reported (said: {found[:3]})")
    else:
        print("  [ok] control: a case that plants no violation of its entry fails the self-test", file=out)
    # (2) an entry whose path names nothing (a typo, a renamed method) enforces nothing, and clippy says so
    with tempfile.TemporaryDirectory(prefix="azlin-lints-control-") as tmp:
        (Path(tmp) / "clippy.toml").write_text('disallowed-methods = [\n  { path = "std::path::Path::exits", reason = "a typo: nothing is enforced" },\n]\n', encoding="utf-8")
        CASES["std::path::Path::exits"] = Case("pub fn {n}(" + _PATH + ") -> bool { p.exists() }")
        try:
            found = selftest_config("control 2", Path(tmp), toolchain, quiet)
        finally:
            del CASES["std::path::Path::exits"]
    if not any("does not refer to a reachable" in m for m in found):
        problems.append(f"control 2: an entry that names nothing was not reported (said: {found[:3]})")
    else:
        print("  [ok] control: an entry that names nothing fails the self-test", file=out)
    return problems


def self_test(azul: Path, out=None) -> int:
    out = out or sys.stdout
    failed: List[str] = []
    not_run: List[str] = []
    iso_normal = {e["path"] for e in config_entries(ISO)}
    iso_lints = {e["path"] for e in config_entries(ISO / "lints")}
    for path in sorted(iso_normal - iso_lints):
        failed.append(f"iso/clippy.toml names {path!r} and iso/lints/clippy.toml lacks it: the lint run must stay a superset")
    targets = [("iso/lints", ISO / "lints", toolchain_of(ISO)), ("iso (the config cargo clippy reads)", ISO, toolchain_of(ISO))]
    if not (azul / "Cargo.toml").is_file():
        not_run.append(f"iso/lints for the azul crates: no azul checkout at {azul} (--azul DIR)")
    elif toolchain_of(azul) != toolchain_of(ISO):
        targets.append(("iso/lints for the azul crates", ISO / "lints", toolchain_of(azul)))
    for label, conf, tc in targets:
        try:
            failed += selftest_config(label, conf, tc, out)
        except Broken as e:
            failed.append(str(e))
    try:
        failed += selftest_test_allow(ISO / "lints", toolchain_of(ISO), out)
    except Broken as e:
        failed.append(str(e))
    print("\n== self-test controls: the self-test must fail on wrong input", file=out)
    failed += controls(toolchain_of(ISO), out)
    print("", file=out)
    for n in not_run:
        print(f"[not run] {n}", file=out)
    for f in failed:
        print(f"[FAIL] {f}", file=out)
    if not failed and not not_run:
        print("self-test: every entry has its planted case and every planted violation is caught", file=out)
    return 1 if failed else (3 if not_run else 0)


# ---- main -------------------------------------------------------------------------------------------------------------


def git(*args: str) -> Tuple[int, str, str]:
    """One git question: (exit status, stdout, stderr), in the C locale so that its words can be read."""
    env = dict(os.environ, LC_ALL="C")
    try:
        r = subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, text=True, env=env)
    except OSError as e:
        return 127, "", str(e)
    return r.returncode, r.stdout, r.stderr


def committed_baseline() -> Tuple[Optional[Baseline], str]:
    """The baseline the work tree's may not rise above: the newest gates-green-* tag's copy, else - a tag made before the file
    existed has none - HEAD's: (rows, the ref's name), or (None, why there is none to compare with). "There is none" is only what
    git SAYS: the file is in no tree of the refs, or this is no git work tree; a git that fails to answer is a failed run, never
    "nothing to compare with" (a failed read is not an absent value)."""
    rc, out, err = git("tag", "-l", "gates-green-*")
    if rc != 0:
        if "not a git repository (or any" in err:  # a `.git` file that names nothing says "not a git repository: <path>": a failure
            return None, "not a git work tree: no commit to compare the baseline with"
        raise Broken(f"git tag failed ({rc}): {err.strip()[-200:]}")
    tags = sorted(out.split())
    refs = tags[-1:] + ["HEAD"]
    for ref in refs:
        rc, out, err = git("ls-tree", "--name-only", ref, "--", BASELINE_REL)
        if rc != 0:
            if "Not a valid object name" in err and ref == "HEAD":
                return None, "a repository with no commit yet: no commit to compare the baseline with"
            raise Broken(f"git ls-tree {ref} failed ({rc}): {err.strip()[-200:]}")
        if out.strip():
            rc, out, err = git("show", f"{ref}:{BASELINE_REL}")
            if rc != 0:
                raise Broken(f"git show {ref}:{BASELINE_REL} failed ({rc}): {err.strip()[-200:]}")
            return parse_baseline(out), ref
    return None, f"{BASELINE_REL} is new since {' and '.join(refs)}"


def reference_note(ref: str) -> Optional[str]:
    """Why the reference is HEAD and no green tag, said and never hidden (X-DELTA-STRUCT4-8): with HEAD as the reference a row that
    an earlier commit raised is not seen. The tag is the owner's: `git tag gates-green-<date>` after a green run of the suites."""
    if ref != "HEAD":
        return None
    rc, out, _err = git("tag", "-l", "gates-green-*")
    tags = sorted(out.split()) if rc == 0 else []
    if tags:
        why = f"the newest green tag, {tags[-1]}, holds no {BASELINE_REL} (it is older than the file)"
    else:
        why = "no gates-green-<date> tag exists yet"
    return (
        f"the baseline is compared with HEAD, not with a green tag: {why}. A row an earlier commit raised is not seen; "
        "`git tag gates-green-<date>` after a green run of the suites (the owner's step) makes the ratchet real"
    )


def ratchet_failures(base: Baseline, committed: Optional[Baseline], ref: str, allow_new: Sequence[str]) -> List[str]:
    """What the baseline of the work tree breaks against the reference: a refused --allow-new, a row that rose, a row that is new."""
    if committed is None:
        return []
    return allow_new_problems(committed, allow_new, ref) + raised_since(committed, base, allow_new)


def ratchet(allow_new: Sequence[str], out=None) -> int:
    """`--ratchet`: the baseline of the work tree against the committed one, with no cargo (cheap enough for `ci-local.sh --tests`)."""
    out = out or sys.stdout
    try:
        text = BASELINE.read_text(encoding="utf-8") if BASELINE.exists() else ""
        base = parse_baseline(text) if text else {}
        committed, ref = committed_baseline()
    except Broken as e:
        print(f"lints.py: {e}", file=sys.stderr)
        return 1
    failures = ratchet_failures(base, committed, ref, allow_new)
    if committed is None:
        print(f"note: {ref}: nothing to compare the baseline's rises with", file=out)
    note = reference_note(ref)
    if note:
        print(f"note: {note}", file=out)
    for m in failures:
        print(f"[FAIL] {m}", file=out)
    print(f"lints ratchet: {BASELINE_REL} of the work tree against {ref}: {len(base)} row(s), {len(failures)} failure(s)", file=out)
    return 1 if failures else 0


def main(argv: Optional[Sequence[str]] = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--crate", action="append", default=[], metavar="NAME")
    ap.add_argument("--sites", action="store_true")
    ap.add_argument("--write-baseline", action="store_true")
    ap.add_argument("--allow-new", action="append", default=[], metavar="CRATE")
    ap.add_argument("--ratchet", action="store_true")
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--jobs", type=int, default=2)
    ap.add_argument("--azul", default=None)
    args = ap.parse_args(argv)
    azul = azul_dir(args.azul)
    if args.self_test:
        return self_test(azul)
    for n in args.crate + args.allow_new:
        if n not in CRATE_NAMES:
            pending = " (the azul crates wait for their sweep, ARCH30-3C)" if n in {c.name for c in AZUL_CRATES_PENDING} else ""
            print(f"lints.py: {n!r} is no crate of CRATES ({', '.join(CRATE_NAMES)}){pending}", file=sys.stderr)
            return 2
    if args.ratchet:
        return ratchet(args.allow_new)
    chosen = [c for c in CRATES if not args.crate or c.name in args.crate]
    try:
        text = BASELINE.read_text(encoding="utf-8") if BASELINE.exists() else ""
        base = parse_baseline(text) if text else {}
        committed, ref = committed_baseline()
    except Broken as e:
        print(f"lints.py: {e}", file=sys.stderr)
        return 1
    host = baseline_host(text)
    if host and host != HOST:
        # a count is the count of one platform: azinit's init/ is cfg(target_os = "linux") and is not compiled on a Mac
        print(f"[not run] the baseline was counted on {host} and this is {HOST}: the sites of cfg(target_os) code differ, so the counts are not comparable")
        return 3
    failures: List[str] = []
    not_run: List[str] = []
    lowerable: List[str] = []
    per_crate: Dict[str, Dict[str, Row]] = {}
    for c in chosen:
        if c.repo == "azul" and not (azul / c.path / "Cargo.toml").is_file():
            not_run.append(f"{c.name}: no {azul / c.path} (an azul checkout beside this repository? --azul DIR)")
            continue
        if not (lints_dir() / "clippy.toml").is_file():
            failures.append(f"{c.name}: no {lints_dir() / 'clippy.toml'}")
            continue
        try:
            r = sweep(c, args.jobs, azul)
        except Broken as e:
            failures.append(f"{c.name}: {e}")
            continue
        if r.error:
            failures.append(f"{c.name}: the run did not complete: {r.error}")
            print(f"\n== {c.name}: FAILED to run: {r.error}")
            continue
        # its rows are being made: there is no baseline to be above - only for a crate that has no row at the reference
        entering = args.write_baseline and c.name in args.allow_new and may_enter(committed, c.name)
        v, problems = show(r, base, args.sites, init=entering)
        per_crate[c.name] = r.counts()
        failures += problems if entering else v.regressions + problems
        lowerable += [] if entering else v.lowerable
    print()
    # the baseline of the work tree may not rise above the committed one
    if committed is None:
        print(f"note: {ref}: nothing to compare the baseline's rises with")
    else:
        failures += ratchet_failures(base, committed, ref, args.allow_new)
    note = reference_note(ref)
    if note:
        print(f"note: {note}")
    if args.write_baseline and not failures:
        try:
            BASELINE.parent.mkdir(parents=True, exist_ok=True)
            BASELINE.write_text(render_baseline(lowered(base, per_crate, [c for c in args.allow_new if may_enter(committed, c)])), encoding="utf-8")
            print(f"wrote {BASELINE_REL} for {', '.join(per_crate) or 'no crate'}")
            lowerable = []
        except Broken as e:
            failures.append(str(e))
    slack = os.environ.get("GATE_SLACK") == "fail"
    for m in lowerable:
        print(f"{'FAIL' if slack else 'note'}: lower the baseline: {m}: `python3 scripts/lints.py --write-baseline` on a clean tree")
    if slack:
        failures += [f"a baseline row is above the code: {m}" for m in lowerable]
    for n in not_run:
        print(f"[not run] {n}")
    for m in failures:
        print(f"[FAIL] {m}")
    ran = ", ".join(per_crate) or "none"
    print(f"lints: ran {ran}; {len(failures)} failure(s), {len(not_run)} crate(s) not run")
    return 1 if failures else (3 if not_run else 0)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Broken as e:
        print(f"lints.py: {e}", file=sys.stderr)
        sys.exit(1)
