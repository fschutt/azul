#!/usr/bin/env python3
"""
ignore_dates.py: a deny.toml ignores an advisory until a day, never for good.

The reason of every ignore begins with "until 2027-03-29: " and counts through that day. From the next day on this check fails and names it, so
that somebody looks again: is there a fixed release now, and does the reason still hold? Either the ignore goes, or it gets a new date.
cargo-deny has no such date of its own.

Reads every deny.toml that git tracks. An ignore without a date fails too.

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
# the same place written in any other form, for example only the number and no reason
NUMBER = re.compile(r'^\s*(?:\{.*?\bid\s*=\s*)?"((?:RUSTSEC|GHSA|CVE)-[^"]+)"', re.M)
UNTIL = re.compile(r"until (\d{4}-\d{2}-\d{2}): ")


def judge(name: str, text: str, today: datetime.date) -> tuple[list[str], int]:
    """The findings of one deny.toml, and how many advisories it ignores."""
    entries = ENTRY.findall(text)
    ignores = NUMBER.findall(text)
    read = {advisory for advisory, _ in entries}
    found = [f"{name}: {advisory}: is ignored without a reason" for advisory in ignores if advisory not in read]
    for advisory, reason in entries:
        match = UNTIL.match(reason)
        try:
            last = datetime.date.fromisoformat(match.group(1)) if match else None
        except ValueError:
            last = None
        if last is None:
            found.append(f'{name}: {advisory}: the reason does not begin with a last day like "until 2027-03-29: "')
        elif today > last:
            found.append(f"{name}: {advisory}: was ignored until {last}. Take the fixed release, or look at the reason again and give it a new date")
    return found, len(ignores)


def main() -> int:
    parser = argparse.ArgumentParser(description="the ignores of every deny.toml whose last day is over")
    parser.add_argument("--today", type=datetime.date.fromisoformat, default=datetime.datetime.now(datetime.timezone.utc).date())
    today = parser.parse_args().today
    files = subprocess.run(["git", "ls-files", "-z", "--", "deny.toml", "*/deny.toml"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    names = sorted(name for name in files.split("\0") if name)
    if not names:
        print("no deny.toml found", file=sys.stderr)
        return 1
    found, ignores = [], 0
    for name in names:
        more, count = judge(name, (ROOT / name).read_text(encoding="utf-8"), today)
        found += more
        ignores += count
    for line in found:
        print(f"[ERROR] {line}")
    print(f"{len(names)} deny.toml: {ignores} ignores with a last day, {len(found)} of them to look at")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
