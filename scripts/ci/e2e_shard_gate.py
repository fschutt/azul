#!/usr/bin/env python3
"""The gate of the sharded e2e scenarios (rust.yml: test_lib_e2e runs n slices, test_lib_e2e_total runs this).

Every slice of layout/tests/e2e_json.rs writes one line (AZ_E2E_SUMMARY_FILE):

    shard=<k>/<n> total=<all scenarios> ran=<scenarios of this slice> passed=.. failed=.. xfailed=.. xpassed=.. skipped=.. pending=..

This script reads the lines of every slice and fails unless the slices are the whole suite and none is red:

  * exactly the n files shard-1.txt .. shard-n.txt exist (a slice that never ran or never uploaded turns the gate red),
  * every line says the same n and the same total, and its tally adds up to its `ran`,
  * the `ran` of all slices add up to `total`, and `total` is the number of scenarios the checkout holds
    (a file with an array holds several; every *.json under e2e/ and layout/tests/e2e_fixtures/),
  * no slice has a failed or an unexpectedly passed scenario.

    e2e_shard_gate.py <dir of the summary files> <n> [--expected <scenarios>]
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LINE = re.compile(
    r"^shard=(\d+)/(\d+) total=(\d+) ran=(\d+) passed=(\d+) failed=(\d+) xfailed=(\d+) xpassed=(\d+) skipped=(\d+) pending=(\d+)\s*$"
)
FIELDS = ("passed", "failed", "xfailed", "xpassed", "skipped", "pending")


def count_scenarios(root: Path) -> int:
    """The scenarios the harness loads: one per file, one per element of a file that holds an array."""
    total = 0
    for folder in (root / "e2e", root / "layout" / "tests" / "e2e_fixtures"):
        for path in sorted(folder.rglob("*.json")):
            data = json.loads(path.read_text(encoding="utf-8"))
            total += len(data) if isinstance(data, list) else 1
    return total


def parse(path: Path) -> dict[str, int]:
    lines = [line for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    if len(lines) != 1:
        raise ValueError(f"{path.name}: expected one summary line, found {len(lines)}")
    match = LINE.match(lines[0])
    if not match:
        raise ValueError(f"{path.name}: cannot read the summary line: {lines[0]!r}")
    keys = ("k", "n", "total", "ran") + FIELDS
    return dict(zip(keys, (int(v) for v in match.groups())))


def check(summaries: Path, n: int, expected: int) -> tuple[list[str], dict[str, int]]:
    """The findings (empty when the gate is green) and the tally of all slices."""
    findings: list[str] = []
    tally = {name: 0 for name in ("ran",) + FIELDS}
    for k in range(1, n + 1):
        path = summaries / f"shard-{k}.txt"
        if not path.is_file():
            findings.append(f"slice {k}/{n} left no summary: it never ran, failed before its test, or did not upload")
            continue
        try:
            row = parse(path)
        except ValueError as error:
            findings.append(str(error))
            continue
        if (row["k"], row["n"]) != (k, n):
            findings.append(f"{path.name} says slice {row['k']}/{row['n']}, expected {k}/{n}")
        if row["total"] != expected:
            findings.append(f"slice {k}/{n} saw {row['total']} scenarios, the checkout holds {expected}")
        if sum(row[f] for f in FIELDS) != row["ran"]:
            findings.append(f"slice {k}/{n}: the tally adds up to {sum(row[f] for f in FIELDS)}, it says it ran {row['ran']}")
        if row["failed"] or row["xpassed"]:
            findings.append(f"slice {k}/{n} is red: {row['failed']} failed, {row['xpassed']} unexpectedly passed")
        for name in tally:
            tally[name] += row[name]
    extra = sorted(p.name for p in summaries.glob("*.txt") if not re.fullmatch(rf"shard-(?:[1-9]\d*)\.txt", p.name))
    extra += sorted(p.name for p in summaries.glob("shard-*.txt") if int(re.sub(r"\D", "", p.name) or 0) > n)
    if extra:
        findings.append(f"unexpected summary files: {', '.join(sorted(set(extra)))}")
    if tally["ran"] != expected:
        findings.append(f"expected {expected} scenario(s); accounted {tally['ran']}")
    return findings, tally


def main(argv: list[str]) -> int:
    if len(argv) < 3:
        sys.stderr.write(__doc__ or "")
        return 2
    summaries, n = Path(argv[1]), int(argv[2])
    expected = int(argv[argv.index("--expected") + 1]) if "--expected" in argv else count_scenarios(ROOT)
    if expected < 1 or n < 1:
        print("FATAL: no scenarios, or no slices: the gate would be vacuous")
        return 1
    findings, tally = check(summaries, n, expected)
    for finding in findings:
        print(f"::error::{finding}")
    print(
        f"expected {expected} scenario(s) in {n} slice(s); accounted {tally['ran']}; "
        f"test result: {'FAILED' if findings else 'ok'}. {tally['passed']} passed; {tally['failed']} failed; "
        f"{tally['xfailed']} xfailed; {tally['xpassed']} xpassed; {tally['skipped']} skipped; {tally['pending']} pending"
    )
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
