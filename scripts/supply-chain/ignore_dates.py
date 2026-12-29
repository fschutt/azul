#!/usr/bin/env python3
"""
ignore_dates.py: the advisories that a deny.toml ignores until a day.

An ignore whose reason begins with "until 2027-03-29: " counts through that day. From the next day on this check fails and names it, so
that somebody looks again: is there a fixed release now, and does the reason still hold? Either the ignore goes, or it gets a new date.
cargo-deny has no such date of its own.

Reads every deny.toml that git tracks. An ignore without a date is counted in the last line and passes.

Usage:
    ignore_dates.py                    today
    ignore_dates.py --today 2027-04-01 as on that day
"""
from __future__ import annotations

import argparse
import datetime
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ENTRY = re.compile(r'^\s*\{\s*id\s*=\s*"([^"]+)"\s*,\s*reason\s*=\s*"((?:[^"\\]|\\.)*)"', re.M)
UNTIL = re.compile(r"until (\d{4}-\d{2}-\d{2}): ")


def judge(name: str, text: str, today: datetime.date) -> tuple[list[str], int, int]:
    """The findings of one deny.toml, its ignores with a date and those without."""
    found, dated, undated = [], 0, 0
    for advisory, reason in ENTRY.findall(text):
        if not reason.lower().startswith("until"):
            undated += 1
            continue
        dated += 1
        match = UNTIL.match(reason)
        try:
            last = datetime.date.fromisoformat(match.group(1)) if match else None
        except ValueError:
            last = None
        if last is None:
            found.append(f'{name}: {advisory}: the reason begins with "until" and no date like "until 2027-03-29: " follows')
        elif today > last:
            found.append(f"{name}: {advisory}: was ignored until {last}. Take the fixed release, or look at the reason again and give it a new date")
    return found, dated, undated


def main() -> int:
    parser = argparse.ArgumentParser(description="the ignores of every deny.toml whose last day is over")
    parser.add_argument("--today", type=datetime.date.fromisoformat, default=datetime.datetime.now(datetime.timezone.utc).date())
    today = parser.parse_args().today
    files = subprocess.run(["git", "ls-files", "-z", "--", "deny.toml", "*/deny.toml"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    names = sorted(name for name in files.split("\0") if name)
    if not names:
        print("no deny.toml found", file=sys.stderr)
        return 1
    found, dated, undated = [], 0, 0
    for name in names:
        more, with_date, without = judge(name, (ROOT / name).read_text(encoding="utf-8"), today)
        found += more
        dated += with_date
        undated += without
    for line in found:
        print(f"[ERROR] {line}")
    print(f"{len(names)} deny.toml: {dated} ignores with a last day, {len(found)} of them to look at; {undated} without one")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
