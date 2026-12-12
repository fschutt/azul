#!/usr/bin/env python3
"""
hold_back_young.py — after `cargo update`, walk every version the 14-day floor refuses back down.

`cargo update` takes the newest release of every crate. The cooldown gate (lockfile_guard.py
--check cooldown --changed-only) then refuses each version that is younger than the floor and that
the base ref did not have. This script does what a person would do by hand for each of them:

    cargo update -p <crate>@<version> --precise <newest older version of the same line that is old enough>

It repeats until nothing young is left (a crate that needs a younger release of another crate only
goes down after that one has gone down) and prints what it held back, with the date each version
becomes allowed. It never goes below a version that the base ref's Cargo.lock holds. It reads the exceptions the gate itself reads: scripts/supply-chain/cooldown-exempt.txt,
the dated `EXEMPT+=(--exempt ...)` blocks of .github/workflows/supply-chain.yml, and the versions
the owner approved in scripts/supply-chain/cooldown-approved.toml (those are never lowered).

    cargo update
    python3 scripts/supply-chain/hold_back_young.py            # against origin/master
    python3 scripts/supply-chain/hold_back_young.py --dry-run  # only list the young versions

A crate with a lock of its own is held back the same way: `--manifest-path examples/azul-localai-candle/Cargo.toml`
(after `cargo update --manifest-path ...`, or `cargo generate-lockfile` for a lock that is new).

A version that is young and has no older release in its line (a yank replacement, for example) is
reported and left alone: it needs a dated exception in supply-chain.yml with its reason, or a
different parent version. The script never edits a manifest.
"""
from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import time
from datetime import datetime, timedelta, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import lockfile_guard as lg  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
WORKFLOW = ROOT / ".github" / "workflows" / "supply-chain.yml"
EXEMPT_FILE = Path(__file__).resolve().parent / "cooldown-exempt.txt"


def semver_key(v: str):
    m = re.match(r"(\d+)\.(\d+)\.(\d+)(?:-([^+]+))?(?:\+.*)?$", v)
    if not m:
        return (0, 0, 0, 0, v)
    a, b, c, pre = m.groups()
    return (int(a), int(b), int(c), 0 if pre else 1, pre or "")


def line_of(v: str):
    """The semver-compatible line of a version: 1.x, 0.3.x or 0.0.3."""
    a, b, c = (v.split("+")[0].split("-")[0].split(".") + ["0", "0"])[:3]
    if a != "0":
        return (a,)
    return (a, b) if b != "0" else (a, b, c)


def exempt_names(today: str) -> set[str]:
    names: set[str] = set()
    for line in EXEMPT_FILE.read_text(encoding="utf-8").splitlines():
        line = line.split("#", 1)[0].strip()
        if line:
            names.add(line)
    text = WORKFLOW.read_text(encoding="utf-8")
    for m in re.finditer(r'if \[\[ "\$\(date -u \+%F\)" < "(\d{4}-\d\d-\d\d)" \]\]; then\s*\n\s*EXEMPT\+=\(([^)]*)\)', text):
        if today < m.group(1):
            names.update(re.findall(r"--exempt\s+(\S+)", m.group(2)))
    return names


def young_versions(min_age: int, base_ref: str, exempt: set[str], cache: lg.Cache,
                   lock_path: Path = Path("Cargo.lock")) -> list[tuple[str, str, str]]:
    lock = lg.parse_lock(ROOT / lock_path)
    registry = [p for p in lock if p["source"] == lg.CRATES_IO]
    changed = lg.changed_versions(base_ref, lock_path)
    scope = registry if changed is None else [p for p in registry if (p["name"], p["version"]) in changed]
    scope = [p for p in scope if p["name"] not in exempt]
    # A version the owner approved (cooldown-approved.toml) keeps its place: the lane never lowers it.
    approved = lg.load_approved(lg.APPROVED_FILE)
    scope = [p for p in scope if not lg.is_approved(p, approved)]
    pub = lg.fetch_published(scope, cache)
    unknown = [f'{p["name"]} {p["version"]}' for p in scope if (p["name"], p["version"]) not in pub]
    if unknown:
        raise SystemExit(f"error: crates.io gave no publish date for {len(unknown)} version(s), so the age "
                         f"cannot be checked: {', '.join(unknown[:8])}{' ...' if len(unknown) > 8 else ''}. "
                         "Run it again later.")
    now = datetime.now(timezone.utc)
    out = []
    for p in scope:
        iso = pub.get((p["name"], p["version"]))
        if iso and (now - lg.parse_published(iso)).days < min_age:
            out.append((p["name"], p["version"], iso))
    return out


def base_versions(base_ref: str, lock_path: Path = Path("Cargo.lock")) -> set[tuple[str, str]]:
    """The (name, version) pairs of the registry packages in the base ref's Cargo.lock (a lock the base ref does not have: none)."""
    r = subprocess.run(["git", "show", f"{base_ref}:{lock_path}"], cwd=ROOT, capture_output=True, text=True)
    out: set[tuple[str, str]] = set()
    if r.returncode != 0:
        return out
    for block in r.stdout.split("[[package]]")[1:]:
        n = re.search(r'(?m)^name = "(.+)"$', block)
        v = re.search(r'(?m)^version = "(.+)"$', block)
        s = re.search(r'(?m)^source = "(.+)"$', block)
        if n and v and s and s.group(1) == lg.CRATES_IO:
            out.add((n.group(1), v.group(1)))
    return out


def older_candidates(name: str, version: str) -> list[str]:
    body = lg._get(f"{lg.SPARSE}/{lg.index_path(name)}").decode("utf-8", "replace")
    found = []
    for line in body.splitlines():
        if not line.strip():
            continue
        d = json.loads(line)
        v = d["vers"]
        if d.get("yanked") or "-" in v.split("+")[0]:
            continue
        if line_of(v) == line_of(version) and semver_key(v) < semver_key(version):
            found.append(v)
    return sorted(found, key=semver_key, reverse=True)


def pick_target(name: str, candidates: list[str], in_base: set[tuple[str, str]], min_age: int, cache: lg.Cache) -> str | None:
    """The newest of `candidates` (newest first) that may stay in the lock: a release the base ref already
    holds is no change of ours, so it is never refused and the script never goes below it; any other
    release must be at least `min_age` days old."""
    for cand in candidates:
        if (name, cand) in in_base:
            return cand
        d = lg.fetch_published([{"name": name, "version": cand}], cache).get((name, cand))
        if not d:
            raise SystemExit(f"error: crates.io gave no publish date for {name} {cand}. Run it again later.")
        if (datetime.now(timezone.utc) - lg.parse_published(d)).days >= min_age:
            return cand
    return None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--base-ref", default="origin/master")
    ap.add_argument("--manifest-path", type=Path, default=Path("Cargo.toml"),
                    help="the manifest whose Cargo.lock is held back (from the repository root)")
    ap.add_argument("--min-age-days", type=int, default=14)
    ap.add_argument("--cache", type=Path, default=ROOT / "target" / "hold-back-cache.json")
    ap.add_argument("--dry-run", action="store_true")
    args = ap.parse_args()

    today = datetime.now(timezone.utc).strftime("%Y-%m-%d")
    exempt = exempt_names(today)
    cache = lg.Cache(args.cache)
    lock_path = args.manifest_path.parent / "Cargo.lock"
    in_base = base_versions(args.base_ref, lock_path)
    held: dict[tuple[str, str], tuple[str, str]] = {}
    stuck: dict[tuple[str, str], str] = {}

    for rnd in range(1, 15):
        young = young_versions(args.min_age_days, args.base_ref, exempt, cache, lock_path)
        cache.flush()
        young = [y for y in young if (y[0], y[1]) not in stuck]
        print(f"round {rnd}: {len(young)} version(s) younger than {args.min_age_days} days")
        if not young or args.dry_run:
            for n, v, iso in young:
                print(f"  young: {n} {v} (published {iso[:10]})")
            break
        progress = False
        for name, version, iso in young:
            target = pick_target(name, older_candidates(name, version), in_base, args.min_age_days, cache)
            cache.flush()
            if not target:
                stuck[(name, version)] = iso
                print(f"  {name} {version}: no older release of its line is old enough; leave it, add a dated exception or lower its parent")
                continue
            r = subprocess.run(["cargo", "update", "--manifest-path", str(args.manifest_path), "-p", f"{name}@{version}",
                                "--precise", target], cwd=ROOT, capture_output=True, text=True)
            if r.returncode != 0:
                # A younger parent still needs this version: it goes down in a later round.
                print(f"  {name} {version} -> {target}: cargo refused (a parent needs it; tried again next round)")
                continue
            print(f"  {name} {version} (published {iso[:10]}) -> {target}")
            held[(name, version)] = (target, iso)
            progress = True
        if not progress:
            break

    if held or stuck:
        print("\nheld back (crate, held version, newest version, published, allowed from):")
        for (name, version), (target, iso) in sorted(held.items()):
            allowed = (lg.parse_published(iso) + timedelta(days=args.min_age_days)).strftime("%Y-%m-%d")
            print(f"  {name}  {target}  {version}  {iso[:10]}  {allowed}")
        for (name, version), iso in sorted(stuck.items()):
            print(f"  {name}  (none)  {version}  {iso[:10]}  needs an exception")
    return 1 if stuck else 0


if __name__ == "__main__":
    sys.exit(main())
