#!/usr/bin/env python3
"""
osv_guard.py: security advisories for the crates in every Cargo.lock, from OSV (https://osv.dev).

cargo-deny and cargo-audit read the RustSec database. Some advisories for crates are published at GitHub only
and reach RustSec late or never. Example: GHSA-q54r-jf2p-rfr2 for gix was published at GitHub on 2026-10-23, and on
2026-12-28 RustSec had no entry for it, so both tools passed gix 0.89.0. OSV collects the advisories of GitHub,
RustSec and others, and answers for a crate name and a version.

The check reads every Cargo.lock that git tracks, the storage server's and AzCtl's included, and asks OSV about
each crates.io version in them. An advisory that RustSec has too is counted and left to cargo-deny, whose deny.toml
holds the reviewed exceptions. Every other advisory fails the run, with the crate, the lock files and the fixed
version. A request that OSV does not answer after several tries fails the run as well.

A crate from a git repository or a folder has no crates.io version. The report gives their number.

Usage:
    osv_guard.py                     every tracked Cargo.lock
    osv_guard.py --lock iso/Cargo.lock --lock Cargo.lock
    osv_guard.py --json sc-reports/osv.json

Exit 0 when OSV answered and has no advisory beyond RustSec's; 1 otherwise.
"""
from __future__ import annotations

import argparse
import json
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import lockfile_guard as lg  # noqa: E402

API = "https://api.osv.dev/v1"
BATCH = 500  # OSV takes at most 1000 queries in one request
MAX_PAGES = 50


class Unanswered(Exception):
    """OSV gave no usable answer."""


def every_lock(root: Path) -> list[Path]:
    """Every Cargo.lock that git tracks below `root`. Unlike sc.tracked_locks it keeps the locks of iso/ and
    apps/azctl: whether a crate version has an advisory is the same question for every tree."""
    out = subprocess.run(["git", "ls-files", "-z", "--", "Cargo.lock", "*/Cargo.lock"], cwd=root,
                         capture_output=True, text=True, check=True).stdout
    return sorted(Path(p) for p in out.split("\0") if p)


def request(path: str, body: dict | None = None, attempts: int = 4, pause: float = 2.0) -> dict:
    """The JSON answer of OSV. A rate limit, a server error or a broken connection is tried again."""
    data = None if body is None else json.dumps(body).encode("utf-8")
    problem = ""
    for n in range(attempts):
        req = urllib.request.Request(f"{API}/{path}", data=data,
                                     headers={"User-Agent": lg.UA, "Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(req, timeout=60) as r:
                answer = json.loads(r.read())
            if isinstance(answer, dict):
                return answer
            problem = "the answer is no JSON object"
        except urllib.error.HTTPError as e:
            problem = f"HTTP {e.code}"
            if e.code != 429 and e.code < 500:
                break
        except (OSError, ValueError) as e:
            problem = str(e)
        if n + 1 < attempts:
            time.sleep(pause * 2 ** n)
    raise Unanswered(f"{path}: {problem}")


def find_ids(crates: list[tuple[str, str]]) -> dict[tuple[str, str], set[str]]:
    """{(name, version): ids of the advisories OSV has for it}."""
    found: dict[tuple[str, str], set[str]] = {}
    todo = [(crate, None) for crate in crates]
    for _ in range(MAX_PAGES):
        if not todo:
            return found
        following = []
        for at in range(0, len(todo), BATCH):
            part = todo[at:at + BATCH]
            queries = []
            for (name, version), page in part:
                query = {"package": {"name": name, "ecosystem": "crates.io"}, "version": version}
                if page:
                    query["page_token"] = page
                queries.append(query)
            results = request("querybatch", {"queries": queries}).get("results")
            if not isinstance(results, list) or len(results) != len(part):
                raise Unanswered("querybatch: the number of answers differs from the number of questions")
            for (crate, _), result in zip(part, results):
                for advisory in result.get("vulns") or []:
                    found.setdefault(crate, set()).add(advisory["id"])
                if result.get("next_page_token"):
                    following.append((crate, result["next_page_token"]))
        todo = following
    raise Unanswered(f"querybatch: more than {MAX_PAGES} pages")


def is_rustsec(advisory: dict) -> bool:
    return any(i.startswith("RUSTSEC-") for i in [advisory["id"], *(advisory.get("aliases") or [])])


def beyond_rustsec(advisories: list[dict]) -> list[dict]:
    """The advisories of one crate version that RustSec does not have. OSV links two entries by `aliases`, and
    the link may stand on either of them."""
    known = {i for a in advisories if is_rustsec(a) for i in [a["id"], *(a.get("aliases") or [])]}
    return [a for a in advisories
            if not a.get("withdrawn") and not known & {a["id"], *(a.get("aliases") or [])}]


def fixed_versions(advisory: dict, name: str) -> list[str]:
    return sorted({event["fixed"]
                   for affected in advisory.get("affected") or []
                   if (affected.get("package") or {}).get("name") == name
                   for span in affected.get("ranges") or []
                   for event in span.get("events") or [] if "fixed" in event})


def check(locks: list[Path], root: Path) -> dict:
    """{"locks", "crates", "elsewhere", "rustsec", "violations"}; raises Unanswered."""
    where: dict[tuple[str, str], list[str]] = {}
    elsewhere = set()
    for lock in locks:
        for p in lg.parse_lock(root / lock):
            crate = (p["name"], p["version"])
            if p["source"] == lg.CRATES_IO:
                if lock.as_posix() not in where.setdefault(crate, []):
                    where[crate].append(lock.as_posix())
            else:
                elsewhere.add(crate)
    ids = find_ids(sorted(where))
    details = {i: request(f"vulns/{i}") for i in sorted(set().union(*ids.values()))}
    violations = []
    rustsec = 0
    for crate in sorted(ids):
        advisories = [details[i] for i in sorted(ids[crate])]
        rest = beyond_rustsec(advisories)
        rustsec += sum(1 for a in advisories if is_rustsec(a))
        for a in rest:
            violations.append({"crate": crate[0], "version": crate[1], "id": a["id"], "locks": where[crate],
                               "published": (a.get("published") or "")[:10], "summary": a.get("summary") or "",
                               "fixed": fixed_versions(a, crate[0])})
    return {"locks": [p.as_posix() for p in locks], "crates": len(where), "elsewhere": len(elsewhere),
            "rustsec": rustsec, "violations": violations}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    ap.add_argument("--lock", type=Path, action="append", default=[], metavar="CARGO.LOCK",
                    help="a lock to check, as a path from --root (repeatable); default: every Cargo.lock that git tracks")
    ap.add_argument("--json", type=Path)
    args = ap.parse_args()

    locks = args.lock or every_lock(args.root)
    if not locks:
        print("error: no Cargo.lock to check", file=sys.stderr)
        return 1
    try:
        report = check(locks, args.root)
    except Unanswered as e:
        print(f"error: OSV did not answer, so the crates are unchecked: {e}", file=sys.stderr)
        return 1
    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps(report, indent=2), encoding="utf-8")

    print(f"OSV: {report['crates']} crates.io versions in {len(locks)} lock(s): {', '.join(report['locks'])}")
    print(f"  from git or a folder, not asked: {report['elsewhere']}")
    print(f"  also in RustSec, judged by cargo-deny: {report['rustsec']}")
    for v in report["violations"]:
        fixed = ", ".join(v["fixed"]) or "no fixed version"
        print(f"ADVISORY {v['crate']} {v['version']}: {v['id']} ({v['published']}) {v['summary']}\n"
              f"    fixed in: {fixed}; in {', '.join(v['locks'])}; https://osv.dev/vulnerability/{v['id']}")
    print(f"\n{len(report['violations'])} advisory(ies) that RustSec does not have")
    return 1 if report["violations"] else 0


if __name__ == "__main__":
    sys.exit(main())
