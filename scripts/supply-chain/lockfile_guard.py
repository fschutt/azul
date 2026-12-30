#!/usr/bin/env python3
"""
lockfile_guard.py — which crate VERSIONS are allowed into the tree.

THE THREAT THIS COVERS AND `dependency-justifications.toml` DOES NOT. That file
answers "why is this crate here", keyed by crate NAME. It is the right question
and it stops a dependency being added quietly. It is also, by construction,
blind to the attack that actually happened on 2026-08-20: `arrayref`,
`internment` and `append-only-vec` were already in thousands of trees, already
justified by anyone who justifies dependencies, when a compromised maintainer
account published new versions of all three inside a 23-minute window. The only
change was one line of Cargo.toml pulling in `proc-macro1`. Exposure was 86–107
minutes. A name-keyed allowlist says yes to every one of those releases.

No lock may hold a crate that deny.toml refuses by name ([bans] deny). That is looked at in every run, whatever --check says: it reads two
files, and cargo-deny only reports in rust.yml.

Four checks, in increasing cost:

  --check vendor    every vendored file matches the registry's published
                    checksum (offline, seconds). Catches a tampered vendor tree
                    and a lockfile checksum that disagrees with the crate.
  --check yanked    no locked version is yanked. The arrayref attacker YANKED
                    the good releases to force resolution onto the malicious
                    one, so "is anything in my lockfile yanked" is a live
                    question, not hygiene.
  --check cksum     lockfile checksums match the registry index.
  --check cooldown  no locked version is younger than --min-age-days. This is
                    RFC 3923 `min-publish-age`, which is merged but whose
                    client-side half had not shipped when arrayref happened —
                    two days after the stabilisation PR entered final comment
                    period. A 14-day floor turns a 107-minute exposure window
                    into a non-event, because the malicious version is yanked
                    long before any build is allowed to resolve it.

A version the OWNER approved for the lock skips the floor: cooldown-approved.toml names it with its
checksum. The entry counts only when name, version and checksum all equal the line of Cargo.lock. A
newer version, another version or another checksum of the same crate falls under the floor again,
so a transitive update or a quick rebuild cannot slide in behind an approval. Every other check
(yanked, cksum, cargo-deny and cargo-audit, cargo-vet, the build-script policy) still applies.

A version whose publish date crates.io did not give (rate limit, outage) is a violation, not a pass:
the lookup is tried again with a pause, a failed lookup is never cached, and what stays unanswered
is reported as UNKNOWN-AGE. An unknown age is not an old age.

Cooldown needs one crates.io API request per crate and that API is rate-limited,
so by default it runs only over versions that CHANGED against a base ref
(`--changed-only`), which is both the fast path and the interesting one: a
lockfile diff is exactly where a poisoned release enters.

Every tracked Cargo.lock is checked, not only the root one: a library that ships from a crate with a
lock of its own (libs/localai-candle, the on-device AI runtime of the demo apps) is gated like the
workspace. Without --lock the guard reads every Cargo.lock that git tracks; --lock names them (repeatable).
The vendor tree holds the crates of all of them (`cargo vendor --sync <manifest> vendor`).

Usage:
    lockfile_guard.py --check vendor --vendor vendor/
    lockfile_guard.py --check yanked --check cksum
    lockfile_guard.py --check cooldown --changed-only --base-ref origin/master
    lockfile_guard.py --check all --vendor vendor/ --min-age-days 14
    lockfile_guard.py --list-locks

Exit 0 when every locked version passes the selected checks; 1 otherwise.
"""
from __future__ import annotations

import argparse
import concurrent.futures as cf
import hashlib
import http.client
import json
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sc_common as sc  # noqa: E402

CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
SPARSE = "https://index.crates.io"
API = "https://crates.io/api/v1/crates"
UA = "azul-supply-chain-gate (+https://github.com/fschutt/azul)"


# ---------------------------------------------------------------------------

def parse_lock(path: Path) -> list[dict]:
    """[[package]] blocks. Regex, not a TOML library — same portability reason
    as everywhere else in this directory, and the shape is fixed by cargo."""
    if not path.is_file():
        raise SystemExit(f"error: {path} not found")
    out = []
    for blk in path.read_text(encoding="utf-8").split("[[package]]")[1:]:
        name = re.search(r'(?m)^name = "(.+)"$', blk)
        ver = re.search(r'(?m)^version = "(.+)"$', blk)
        src = re.search(r'(?m)^source = "(.+)"$', blk)
        cks = re.search(r'(?m)^checksum = "(.+)"$', blk)
        if name and ver:
            out.append({"name": name.group(1), "version": ver.group(1),
                        "source": src.group(1) if src else None,
                        "checksum": cks.group(1) if cks else None})
    return out


def merge_locks(paths: list[Path]) -> list[dict]:
    """The packages of several locks as one list. A package that two locks hold alike (a path crate, a version
    both resolved) is listed once; the same name and version with another checksum is listed twice, so a
    checksum that differs between two locks is seen by every check."""
    seen: set[tuple] = set()
    out: list[dict] = []
    for path in paths:
        for p in parse_lock(path):
            key = (p["name"], p["version"], p["source"], p["checksum"])
            if key not in seen:
                seen.add(key)
                out.append(p)
    return out


DENY_FILE = sc.ROOT / "deny.toml"


def refused_names(path: Path) -> dict[str, str]:
    """The crates of `[bans] deny` in a deny.toml, each with its reason. One entry stands on one line."""
    text = path.read_text(encoding="utf-8")
    bans = re.search(r"(?ms)^\[bans\]$(.*?)(?=^\[|\Z)", text)
    listed = re.search(r"(?ms)^deny = \[$(.*?)^\]$", bans.group(1)) if bans else None
    if listed is None:
        raise SystemExit(f"error: {path} has no list `deny` in [bans]")
    out: dict[str, str] = {}
    for line in listed.group(1).splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        entry = re.fullmatch(r'\{ crate = "([A-Za-z0-9_-]+)", reason = "([^"]+)" \},', line)
        if entry is None:
            raise SystemExit(f"error: {path}: this line of [bans] deny is not {{ crate = \"NAME\", reason = \"WHY\" }}: {line}")
        out[entry.group(1)] = entry.group(2)
    if not out:
        raise SystemExit(f"error: {path} refuses no crate by name")
    return out


APPROVED_FIELDS = ("name", "version", "checksum", "published", "reason", "approved_by", "approved")
APPROVED_FILE = Path(__file__).resolve().parent / "cooldown-approved.toml"


def load_approved(path: Path | None) -> list[dict]:
    """The [[approved]] entries of cooldown-approved.toml. A missing file is no approvals. A malformed
    entry (a missing or unknown field, a line that is not `key = "value"`) stops the run: an approval
    that cannot be read must never be read as 'no floor'. Regex, like parse_lock, for the same reason."""
    if path is None or not path.is_file():
        return []
    entries: list[dict] = []
    for blk in re.split(r"(?m)^\[\[approved\]\][ \t]*$", path.read_text(encoding="utf-8"))[1:]:
        entry: dict = {}
        for raw in blk.splitlines():
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            if line.startswith("["):
                break  # the next table
            m = re.match(r'^([a-z_]+)\s*=\s*"((?:[^"\\]|\\.)*)"\s*(?:#.*)?$', line)
            if not m or m.group(1) not in APPROVED_FIELDS:
                raise SystemExit(f"error: {path}: cannot read this line of an [[approved]] entry: {line}")
            entry[m.group(1)] = m.group(2)
        missing = [f for f in APPROVED_FIELDS if not entry.get(f)]
        if missing:
            raise SystemExit(f"error: {path}: an [[approved]] entry ({entry.get('name', '?')} "
                             f"{entry.get('version', '?')}) lacks: {', '.join(missing)}")
        entries.append(entry)
    return entries


def is_approved(pkg: dict, approved: list[dict]) -> bool:
    """Whether the owner approved exactly this lock line: name AND version AND checksum equal."""
    if not pkg.get("checksum"):
        return False
    return any(e["name"] == pkg["name"] and e["version"] == pkg["version"]
               and e["checksum"] == pkg["checksum"] for e in approved)


def parse_published(iso: str) -> datetime:
    """The `created_at` of crates.io as a datetime. The python3 of ubuntu-22.04 is 3.10, whose fromisoformat reads a
    fraction of exactly 3 or 6 digits, and crates.io leaves the trailing zeros off ("2026-11-28T12:52:29.08852+00:00"):
    about one version in ten made the gate raise. The fraction is padded to 6 digits first."""
    s = iso.strip().replace("Z", "+00:00")
    m = re.match(r"^(.*?T\d\d:\d\d:\d\d)(?:\.(\d+))?(.*)$", s)
    if m:
        head, frac, zone = m.groups()
        s = head + ("." + frac[:6].ljust(6, "0") if frac else "") + zone
    when = datetime.fromisoformat(s)
    return when if when.tzinfo else when.replace(tzinfo=timezone.utc)


def index_path(name: str) -> str:
    n = name.lower()
    if len(n) == 1:
        return f"1/{n}"
    if len(n) == 2:
        return f"2/{n}"
    if len(n) == 3:
        return f"3/{n[0]}/{n}"
    return f"{n[:2]}/{n[2:4]}/{n}"


def _get(url: str, timeout: int = 20) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.read()


class Cache:
    """Disk cache of the publish dates: they never change, and crates.io gives them one by one. The answers of the index are not in it, because
    a version that was yanked since the last run has to be seen."""

    def __init__(self, path: Path | None):
        self.path = path
        self.data: dict = {}
        if path and path.is_file():
            try:
                self.data = json.loads(path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                self.data = {}

    def get(self, key: str):
        return self.data.get(key)

    def put(self, key: str, value) -> None:
        self.data[key] = value

    def flush(self) -> None:
        if self.path:
            self.path.parent.mkdir(parents=True, exist_ok=True)
            self.path.write_text(json.dumps(self.data), encoding="utf-8")


def _index_of(name: str, attempts: int, pause: float) -> dict | None:
    """{version: {"cksum":..., "yanked":...}} of one crate; {} when the index has no such crate, None when it gave no answer that can be read."""
    for n in range(attempts):
        try:
            lines = _get(f"{SPARSE}/{index_path(name)}").decode("utf-8").splitlines()
            rows = [json.loads(line) for line in lines if line.strip()]
            return {row["vers"]: {"cksum": row["cksum"], "yanked": bool(row["yanked"])} for row in rows}
        except urllib.error.HTTPError as e:
            if e.code == 404:
                return {}
            if e.code != 429 and e.code < 500:
                return None
        except (OSError, http.client.HTTPException):
            pass  # no connection, or one that broke: the next try may get through
        except (ValueError, KeyError, TypeError):
            return None
        if n + 1 < attempts:
            time.sleep(pause * 2 ** n)
    return None


def fetch_index(names: list[str], workers: int = 12, attempts: int = 4, pause: float = 1.0) -> dict:
    """{name: {version: {"cksum":..., "yanked":...}}} from the sparse index. A crate that got no answer is missing from the result, and the caller
    must treat that as a failure: a version that nobody could look up is not one that is not yanked."""
    with cf.ThreadPoolExecutor(max_workers=workers) as ex:
        answers = ex.map(lambda name: (name, _index_of(name, attempts, pause)), names)
        return {name: versions for name, versions in answers if versions is not None}


def _created_at(name: str, version: str, attempts: int, pause: float) -> tuple[str, bool]:
    """(date, answered). `answered` is False when crates.io did not give a real answer: rate limit,
    server error, timeout. A 404 is an answer (the version is not on crates.io) with an empty date."""
    for n in range(attempts):
        try:
            body = _get(f"{API}/{name}/{version}")
            return json.loads(body)["version"]["created_at"], True
        except urllib.error.HTTPError as e:
            if e.code == 404:
                return "", True
            if e.code != 429 and e.code < 500:
                return "", False
        except Exception:
            pass
        if n + 1 < attempts:
            time.sleep(pause * 2 ** n)
    return "", False


def fetch_published(pkgs: list[dict], cache: Cache, delay: float = 0.6, attempts: int = 4,
                    pause: float = 2.0, give_up_after: int = 5) -> dict:
    """{(name, version): iso8601} for the versions crates.io gave a date for. Serialised: the
    crates.io API is rate limited. A version that is missing from the result got no date, and the
    caller must treat that as a failure and never as "old enough". A gate that gets itself 429'd
    and then passes is a gate that fails open.

    A rate limit or a server error is tried again with a growing pause. A failed lookup is not
    cached. After `give_up_after` lookups in a row without an answer the rest is left unasked, so a
    dead API ends the run in a minute instead of in an hour."""
    out = {}
    failed_in_a_row = 0
    for p in pkgs:
        key = f"pub:{p['name']}:{p['version']}"
        hit = cache.get(key)
        if not hit and failed_in_a_row < give_up_after:
            hit, answered = _created_at(p["name"], p["version"], attempts, pause)
            if hit:
                cache.put(key, hit)
            failed_in_a_row = 0 if answered else failed_in_a_row + 1
            time.sleep(delay)
        if hit:
            out[(p["name"], p["version"])] = hit
    return out


def changed_versions(base_ref: str, lock: Path) -> set[tuple[str, str]] | None:
    """(name, version) pairs present now and not at `base_ref`."""
    try:
        old = subprocess.run(["git", "show", f"{base_ref}:{lock}"],
                             capture_output=True, text=True, check=True).stdout
    except subprocess.CalledProcessError:
        return None
    prev = set()
    for blk in old.split("[[package]]")[1:]:
        n = re.search(r'(?m)^name = "(.+)"$', blk)
        v = re.search(r'(?m)^version = "(.+)"$', blk)
        if n and v:
            prev.add((n.group(1), v.group(1)))
    now = {(p["name"], p["version"]) for p in parse_lock(lock)}
    return now - prev


def verify_vendor(vendor: Path, lock: list[dict]) -> list[dict]:
    """Every vendored file against the registry checksums cargo recorded.

    `.cargo-checksum.json` is written by cargo from what the registry served, so
    this is an offline integrity check of the whole vendor tree against what
    crates.io published — including the package-level checksum, which must also
    agree with Cargo.lock.
    """
    by_id: dict[tuple[str, str], list[dict]] = {}
    for p in lock:
        by_id.setdefault((p["name"], p["version"]), []).append(p)
    crates = sc.walk_vendor(vendor)
    # A crate that the lock names and that is not there is read by no gate, and cargo compiles it all the same.
    there = {(crate.name, crate.version) for crate in crates}
    problems = [{"crate": f"{name} {version}", "kind": "NOT-VENDORED", "detail": "in the lock file, and not in the vendored sources"}
                for (name, version), locked in sorted(by_id.items()) if (name, version) not in there and any(p["source"] for p in locked)]
    for crate in crates:
        manifest = crate.path / ".cargo-checksum.json"
        if not manifest.is_file():
            # Path/git sources legitimately have none; a registry crate without
            # one cannot be verified and must be said out loud, not skipped.
            if any(p["source"] == CRATES_IO for p in by_id.get((crate.name, crate.version), [])):
                problems.append({"crate": crate.id, "kind": "NO-CHECKSUM-FILE",
                                 "detail": ".cargo-checksum.json missing"})
            continue
        try:
            doc = json.loads(manifest.read_text(encoding="utf-8"))
        except (OSError, ValueError) as e:
            problems.append({"crate": crate.id, "kind": "UNREADABLE", "detail": str(e)})
            continue

        pkg_sum = doc.get("package")
        for locked in by_id.get((crate.name, crate.version), []):
            if locked["checksum"] and pkg_sum and locked["checksum"] != pkg_sum:
                problems.append({"crate": crate.id, "kind": "LOCK-MISMATCH", "detail":
                                 f"Cargo.lock {locked['checksum'][:16]}… vs vendor {pkg_sum[:16]}…"})

        files = doc.get("files", {})
        on_disk = {str(p.relative_to(crate.path)).replace("\\", "/")
                   for p in crate.path.rglob("*") if p.is_file()
                   and p.name != ".cargo-checksum.json"}
        for rel, want in files.items():
            p = crate.path / rel
            if not p.is_file():
                problems.append({"crate": crate.id, "kind": "MISSING",
                                 "detail": rel})
                continue
            got = hashlib.sha256(p.read_bytes()).hexdigest()
            if got != want:
                problems.append({"crate": crate.id, "kind": "MODIFIED",
                                 "detail": f"{rel}: {got[:16]}… != {want[:16]}…"})
        for extra in sorted(on_disk - set(files)):
            problems.append({"crate": crate.id, "kind": "EXTRA-FILE", "detail": extra})
    return problems


# ---------------------------------------------------------------------------

def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--lock", type=Path, action="append", default=[], metavar="CARGO.LOCK",
                    help="a lock to check (repeatable); default: every Cargo.lock that git tracks")
    ap.add_argument("--list-locks", action="store_true",
                    help="print the locks that would be checked, one per line, and stop")
    ap.add_argument("--vendor", type=Path, default=Path("vendor"))
    ap.add_argument("--check", action="append", default=[],
                    choices=("vendor", "yanked", "cksum", "cooldown", "all"))
    ap.add_argument("--min-age-days", type=int, default=14)
    ap.add_argument("--exempt", action="append", default=[], metavar="CRATE",
                    help="crate exempt from the cooldown floor (repeatable)")
    ap.add_argument("--exempt-file", type=Path,
                    default=Path(__file__).resolve().parent / "cooldown-exempt.txt",
                    help="file of cooldown-exempt crate names, one per line")
    ap.add_argument("--approved-file", type=Path, default=APPROVED_FILE,
                    help="file of crate versions the owner approved for the lock (cooldown-approved.toml)")
    ap.add_argument("--changed-only", action="store_true")
    ap.add_argument("--base-ref", default="origin/master")
    ap.add_argument("--cache", type=Path, default=Path(".supply-chain-cache.json"))
    ap.add_argument("--no-cache", action="store_true")
    ap.add_argument("--json", type=Path)
    ap.add_argument("--report-only", action="store_true")
    args = ap.parse_args()

    locks = args.lock or sc.tracked_locks()
    if args.list_locks:
        print("\n".join(p.as_posix() for p in locks))
        return 0

    checks = set(args.check) or {"vendor", "yanked", "cksum"}
    if "all" in checks:
        checks = {"vendor", "yanked", "cksum", "cooldown"}

    lock = merge_locks(locks)
    registry = [p for p in lock if p["source"] == CRATES_IO]
    cache = Cache(None if args.no_cache else args.cache)
    violations: list[dict] = []
    md = [f"## 📌 Lockfile integrity — {len(lock)} packages "
          f"({len(registry)} from crates.io) in {len(locks)} lock(s): {', '.join(str(p) for p in locks)}", ""]

    refused = refused_names(DENY_FILE)
    banned = [p for p in lock if p["name"] in refused]
    violations += [{"kind": "REFUSED", "crate": f'{p["name"]} {p["version"]}', "detail": refused[p["name"]]} for p in banned]
    md.append(f"- **refused by name (deny.toml)**: {'❌ ' + '; '.join(f'{p["name"]} {p["version"]}: {refused[p["name"]]}' for p in banned) if banned else '✅ none of ' + ', '.join(sorted(refused))}")

    if "vendor" in checks:
        problems = verify_vendor(args.vendor, lock)
        violations += [{"kind": p["kind"], "crate": p["crate"], "detail": p["detail"]}
                       for p in problems]
        md.append(f"- **vendor integrity**: {'❌ ' + str(len(problems)) + ' problem(s)' if problems else '✅ every vendored file matches its registry checksum'}")

    scope = registry
    if args.changed_only:
        # Per lock: a lock the base ref does not have (a crate that just got one) is all changed.
        in_scope: set[tuple[str, str]] = set()
        for lock_path in locks:
            changed = changed_versions(args.base_ref, lock_path)
            if changed is None:
                print(f"::warning::could not read {args.base_ref}:{lock_path} — checking everything in it")
                changed = {(p["name"], p["version"]) for p in parse_lock(lock_path) if p["source"] == CRATES_IO}
            in_scope |= changed
        scope = [p for p in registry if (p["name"], p["version"]) in in_scope]
        md.append(f"- **scope**: {len(scope)} version(s) changed against `{args.base_ref}`")

    if checks & {"yanked", "cksum"}:
        idx = fetch_index(sorted({p["name"] for p in scope}))
        yanked = cks_bad = unknown = 0
        for p in scope:
            entry = idx.get(p["name"], {}).get(p["version"])
            if entry is None:
                unknown += 1
                violations.append({"kind": "UNKNOWN", "crate": f'{p["name"]} {p["version"]}',
                                   "detail": "the index of crates.io has no such version" if p["name"] in idx
                                   else "the index of crates.io did not answer for this crate, so nobody knows whether the version is yanked"})
                continue
            if "yanked" in checks and entry["yanked"]:
                yanked += 1
                violations.append({"kind": "YANKED", "crate": f'{p["name"]} {p["version"]}',
                                   "detail": "this version is yanked on crates.io"})
            if "cksum" in checks and p["checksum"] != entry["cksum"]:
                cks_bad += 1
                violations.append({"kind": "CKSUM", "crate": f'{p["name"]} {p["version"]}',
                                   "detail": f'lockfile {str(p["checksum"])[:16]}… != index {str(entry["cksum"])[:16]}…'})
        not_seen = f"❌ {unknown} version(s) could not be looked up" if unknown else ""
        if "yanked" in checks:
            md.append("- **yanked**: " + ("; ".join(filter(None, [f"❌ {yanked}" if yanked else "", not_seen])) or "✅ none"))
        if "cksum" in checks:
            md.append("- **checksums**: " + ("; ".join(filter(None, [f"❌ {cks_bad} mismatched" if cks_bad else "", not_seen]))
                                             or "✅ all match the registry index"))

    if "cooldown" in checks:
        # First-party crates are exempt. The floor defends against a stolen
        # publishing credential; azul publishing its own crate and bumping the
        # lockfile in the same change is not that, and blocking it would make
        # every release red. See cooldown-exempt.txt for the full reasoning.
        exempt = set(args.exempt)
        if args.exempt_file and args.exempt_file.is_file():
            for line in args.exempt_file.read_text(encoding="utf-8").splitlines():
                line = line.split("#", 1)[0].strip()
                if line:
                    exempt.add(line)
        approved = load_approved(args.approved_file)
        approved_in_scope = [p for p in scope if p["name"] not in exempt and is_approved(p, approved)]
        approved_ids = {(p["name"], p["version"]) for p in approved_in_scope}
        # An entry that names a lock version with another checksum approves nothing: say so.
        for p in scope:
            if p["name"] in exempt or (p["name"], p["version"]) in approved_ids:
                continue
            for e in approved:
                if e["name"] == p["name"] and e["version"] == p["version"]:
                    sc.annotate("warning", f'{p["name"]} {p["version"]}: cooldown-approved.toml names this '
                                f'version with another checksum, so it is not approved')
        pub = fetch_published([p for p in scope if p["name"] not in exempt
                               and (p["name"], p["version"]) not in approved_ids], cache)
        now = datetime.now(timezone.utc)
        young = []
        no_date = []
        skipped = sum(1 for p in scope if p["name"] in exempt)
        for p in scope:
            if p["name"] in exempt or (p["name"], p["version"]) in approved_ids:
                continue
            iso = pub.get((p["name"], p["version"]))
            if not iso:
                # No date means the age is unknown. An unknown age is not an old age.
                no_date.append(p)
                violations.append({"kind": "UNKNOWN-AGE",
                                   "crate": f'{p["name"]} {p["version"]}',
                                   "detail": "crates.io gave no publish date, so the floor could not be checked"})
                continue
            when = parse_published(iso)
            age = (now - when).days
            if age < args.min_age_days:
                young.append((p, age))
                violations.append({"kind": "COOLDOWN",
                                   "crate": f'{p["name"]} {p["version"]}',
                                   "detail": f"published {age}d ago, minimum is {args.min_age_days}d"})
        md.append(f"- **cooldown ({args.min_age_days}d)**: "
                  + (f"❌ {len(young)} version(s) too new" if young
                     else f"❌ {len(no_date)} version(s) without a publish date" if no_date
                     else f"✅ all {len(pub)} checked versions are at least {args.min_age_days} days old")
                  + (f" ({skipped} first-party crate(s) exempt)" if skipped else "")
                  + (f" ({len(approved_in_scope)} approved version(s) skip the floor: "
                     + ", ".join(f'{p["name"]} {p["version"]}' for p in approved_in_scope) + ")"
                     if approved_in_scope else ""))

    cache.flush()

    if violations:
        md += ["", "| kind | crate | detail |", "|---|---|---|"]
        md += [f'| **{v["kind"]}** | `{v["crate"]}` | {v["detail"]} |' for v in violations[:60]]
        if len(violations) > 60:
            md.append(f'| … | | {len(violations) - 60} more |')
    sc.summary("\n".join(md))

    if args.json:
        args.json.parent.mkdir(parents=True, exist_ok=True)
        args.json.write_text(json.dumps({"violations": violations}, indent=2), encoding="utf-8")

    for line in md:
        if line.startswith("- "):
            print(line[2:].replace("**", ""))
    for v in violations[:40]:
        sc.annotate("error", f'{v["kind"]}: {v["crate"]} — {v["detail"]}')
    print(f"\n{len(violations)} violation(s)")
    return 0 if (not violations or args.report_only) else 1


if __name__ == "__main__":
    sys.exit(main())
