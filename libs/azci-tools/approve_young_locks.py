#!/usr/bin/env python3
"""approve_young_locks.py: the [[approved]] entries of the young crates in the Cargo.lock of the tool folders.

    python3 libs/azci-tools/approve_young_locks.py --table T1.txt --table T2.txt --table T3.txt            (the plan is printed, the file stays as it is)
    python3 libs/azci-tools/approve_young_locks.py --table T1.txt --table T2.txt --table T3.txt --write    (the entries are appended)

The folders createrepo, gpg-sign and luajit-syntax of libs/azci-tools have a Cargo.lock of their own. The owner approved
the newest versions of their crates (2026-12-17, cooldown skipped). The coordinator confirmed each crate in a table: one
line `[NEW< ]name version sha256 ...` per crate. This script
  1. reads the registry crates of the locks and asks crates.io for the publish date of each (the API of crates.io, one request
     each, the guard's cache and pause),
  2. takes every crate younger than --min-age-days (default 14) that no [[approved]] entry covers yet,
  3. requires that (name, version, checksum) of each stands in a table,
  4. appends one [[approved]] block each to scripts/supply-chain/cooldown-approved.toml (with --write).
A young crate that stands in no table stops the run with exit 1 and no entry is made, so it goes to the coordinator. A crate
that lacks a publish date stops the run too: an unknown age is not an old age. The blocks of one crate (name, version, checksum)
that two locks share are one block that names both folders.
"""
from __future__ import annotations

import argparse
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
sys.path.insert(0, str(ROOT / "scripts" / "supply-chain"))
import lockfile_guard as guard  # noqa: E402

TOOL_FOLDERS = ("createrepo", "gpg-sign", "luajit-syntax")
REASON = "owner approval 2026-12-17 (newest crates first, cooldown skipped) for the lock folder of {tools}; table confirmed by the coordinator"
TABLE_LINE = re.compile(r"^(?:NEW< )?(\S+) (\S+) ([0-9a-f]{64})(?:\s|$)(.*)$")
# a lock that holds the version before the newest one says so in the table line: `trimmed from 0.2.4 (under 2 days old)`
TRIM_NOTE = re.compile(r"trimmed from \S+ \(under \d+ days? old\)")


def read_tables(paths: list[Path]) -> dict[tuple[str, str, str], str]:
    """The (name, version, checksum) lines of the tables, each with its trim note ("" when the line has none)."""
    out: dict[tuple[str, str, str], str] = {}
    for path in paths:
        for line in path.read_text(encoding="utf-8").splitlines():
            m = TABLE_LINE.match(line)
            if m:
                note = TRIM_NOTE.search(m.group(4))
                key = (m.group(1), m.group(2), m.group(3))
                out[key] = note.group(0) if note else out.get(key, "")
    return out


def young_of(packages: list[dict], published: dict, now: datetime, floor_days: int) -> tuple[list[tuple[dict, str]], list[dict]]:
    """(the packages younger than the floor with their publish date, the packages that lack a date)."""
    young: list[tuple[dict, str]] = []
    no_date: list[dict] = []
    for p in packages:
        iso = published.get((p["name"], p["version"]))
        if not iso:
            no_date.append(p)
            continue
        when = guard.parse_published(iso)
        if (now - when).days < floor_days:
            young.append((p, when.strftime("%Y-%m-%d")))
    return young, no_date


def plan(young: list[tuple[dict, str, str]], tables: dict[tuple[str, str, str], str]) -> tuple[list[dict], list[str]]:
    """(the blocks, the crates that stand in no table). `young` holds (package, date, tool folder) of every lock."""
    blocks: dict[tuple[str, str, str], dict] = {}
    unlisted: list[str] = []
    for p, date, tool in young:
        key = (p["name"], p["version"], p["checksum"])
        if key not in tables:
            line = f'{p["name"]} {p["version"]} {p["checksum"]} ({tool})'
            if line not in unlisted:
                unlisted.append(line)
            continue
        block = blocks.setdefault(key, {"name": key[0], "version": key[1], "checksum": key[2], "published": date, "note": tables[key], "tools": []})
        if tool not in block["tools"]:
            block["tools"].append(tool)
    ordered = sorted(blocks.values(), key=lambda b: (b["name"], b["version"]))
    return ordered, unlisted


def block_text(block: dict) -> str:
    tools = " and ".join(block["tools"]) if len(block["tools"]) < 3 else ", ".join(block["tools"][:-1]) + " and " + block["tools"][-1]
    reason = REASON.format(tools=tools) + ("; " + block["note"] if block.get("note") else "")
    return (
        "\n[[approved]]\n"
        f'name = "{block["name"]}"\n'
        f'version = "{block["version"]}"\n'
        f'checksum = "{block["checksum"]}"\n'
        f'published = "{block["published"]}"\n'
        f'reason = "{reason}"\n'
        'approved_by = "owner"\n'
        'approved = "2026-12-17"\n'
    )


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lock", type=Path, action="append", default=[], help="a Cargo.lock (repeatable); default: the three tool folders")
    ap.add_argument("--table", type=Path, action="append", default=[], required=True, help="a lock table of the coordinator (repeatable)")
    ap.add_argument("--approved-file", type=Path, default=guard.APPROVED_FILE)
    ap.add_argument("--min-age-days", type=int, default=14)
    ap.add_argument("--cache", type=Path, default=Path(".supply-chain-cache.json"))
    ap.add_argument("--write", action="store_true", help="append the blocks to the approved file")
    args = ap.parse_args()

    locks = args.lock or [HERE / folder / "Cargo.lock" for folder in TOOL_FOLDERS]
    tables = read_tables(args.table)
    approved = guard.load_approved(args.approved_file)
    cache = guard.Cache(args.cache)
    now = datetime.now(timezone.utc)
    young_all: list[tuple[dict, str, str]] = []
    total = 0
    for lock in locks:
        tool = lock.resolve().parent.name
        packages = [p for p in guard.parse_lock(lock) if p["source"] == guard.CRATES_IO and not guard.is_approved(p, approved)]
        total += len(packages)
        published = guard.fetch_published(packages, cache)
        cache.flush()
        young, no_date = young_of(packages, published, now, args.min_age_days)
        if no_date:
            print(f"{lock}: no publish date for {len(no_date)} crate(s): " + ", ".join(f'{p["name"]} {p["version"]}' for p in no_date), file=sys.stderr)
            print("STOP: an unknown age is not an old age; no entry is written", file=sys.stderr)
            return 1
        young_all += [(p, date, tool) for p, date in young]
    blocks, unlisted = plan(young_all, tables)
    if unlisted:
        print("STOP: these young crates stand in no table; no entry is written, they go to the coordinator:", file=sys.stderr)
        for line in unlisted:
            print("  " + line, file=sys.stderr)
        return 1
    print(f"{total} registry crates in {len(locks)} lock(s) not yet approved, {len(young_all)} younger than {args.min_age_days} days, {len(blocks)} new entries")
    for block in blocks:
        print(f'  {block["name"]} {block["version"]} published {block["published"]} ({", ".join(block["tools"])})')
    if args.write and blocks:
        with args.approved_file.open("a", encoding="utf-8") as out:
            for block in blocks:
                out.write(block_text(block))
        print(f"written: {len(blocks)} blocks to {args.approved_file}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
