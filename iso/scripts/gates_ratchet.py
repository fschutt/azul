#!/usr/bin/env python3
"""gates_ratchet.py - the baselines of the source gates only fall (ARCH29 C3a).

    python3 scripts/gates_ratchet.py <green-ref>                 compare HEAD's baselines with <green-ref>'s
    python3 scripts/gates_ratchet.py <green-ref> --worktree      compare the files on disk instead of HEAD
    python3 scripts/gates_ratchet.py <green-ref> --deny-new      a baseline file that did not exist at <green-ref> fails too
    python3 scripts/gates_ratchet.py <green-ref> --root DIR      the repository (default: the one the current directory is in)

A baseline is the generated debt of one source gate (`<gate>.baseline.tsv`, rows `file<TAB>needle<TAB>count`, written
by GATE_BASELINE=write|init of azlin_proto::pins::gate::kit, which lowers a row and never raises one). The tool cannot
raise a count; this script is the other half, the one that sees a hand edit: every tracked `*.baseline.tsv` is compared
row by row with its copy at <green-ref> (the tag or commit of the last green run), and

  * a count that is higher than at <green-ref>,
  * a row (file and needle) that is new in a baseline that already existed

fail the run (exit 1, one line each). A row that fell or went away is reported and is fine. A baseline file that did not
exist at <green-ref> is a new gate, or a table moved from `Allow::exactly` to a baseline: it is listed, and fails only
with --deny-new (the review reads that the commit says why that debt exists). A baseline deleted since <green-ref> is fine
(the gate's violations are gone). Exit 2: the ref is unknown, a baseline cannot be read or is malformed.

There is no global sum: two lanes never edit the same number, and the ratchet against drift is git, not a constant.
The format is the kit's (`iso/scripts/gates_ratchet.golden.tsv` is one canonical file that the kit's test renders byte
for byte and that test_gates_ratchet.py parses): comment lines `#`, the header, then rows; a count is a positive decimal
without a sign or a leading zero; no blank line, no row twice.
"""
from __future__ import annotations

import argparse
import subprocess
import sys
from typing import Dict, List, Optional, Tuple

HEADER = "file\tneedle\tcount"
SUFFIX = ".baseline.tsv"

Rows = Dict[Tuple[str, str], int]


class Unreadable(Exception):
    """A baseline or a ref that cannot be used: exit 2."""


def lines_of(text: str) -> List[str]:
    """The lines as the kit reads them (Rust's str::lines): split at \\n, a \\r before it dropped, no last empty line."""
    parts = text.split("\n")
    if parts and parts[-1] == "":
        parts.pop()
    return [p[:-1] if p.endswith("\r") else p for p in parts]


def parse(text: str, where: str) -> Rows:
    """The rows of a baseline, or Unreadable with the line (the kit's Table::parse, rule for rule)."""
    rows: Rows = {}
    header = False
    for n, line in enumerate(lines_of(text), 1):
        if line.startswith("#"):
            continue
        if not header:
            if line != HEADER:
                raise Unreadable(f"{where}: line {n}: the first line that is no comment must be the header `file<TAB>needle<TAB>count`, not {line!r}")
            header = True
            continue
        columns = line.split("\t")
        if len(columns) != 3:
            raise Unreadable(f"{where}: line {n}: {len(columns)} column(s) where a row has three: {line!r}")
        file, needle, count = columns
        if not file or not needle:
            raise Unreadable(f"{where}: line {n}: a row names its file and its needle: {line!r}")
        if not (count.isascii() and count.isdigit()) or count.startswith("0"):
            raise Unreadable(f"{where}: line {n}: {count!r} is no count (a positive decimal number, no sign, no leading zero)")
        if (file, needle) in rows:
            raise Unreadable(f"{where}: line {n}: {file} x {needle} twice")
        rows[(file, needle)] = int(count)
    if not header:
        raise Unreadable(f"{where}: no header line `file<TAB>needle<TAB>count`")
    return rows


def git(root: str, *args: str) -> subprocess.CompletedProcess:
    try:
        return subprocess.run(["git", "-C", root, *args], capture_output=True, timeout=120)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise Unreadable(f"git {' '.join(args)}: {e}")


def toplevel(directory: Optional[str]) -> str:
    done = git(directory or ".", "rev-parse", "--show-toplevel")
    if done.returncode != 0:
        raise Unreadable("not in a git work tree: " + done.stderr.decode(errors="replace").strip())
    return done.stdout.decode().strip()


def exists_at(root: str, rev: str, path: str) -> bool:
    """Whether `rev` holds `path`: rev-parse --verify --quiet exits 0 for it, 1 for none, anything else is a failure."""
    done = git(root, "rev-parse", "--verify", "--quiet", f"{rev}:{path}")
    if done.returncode == 0:
        return True
    if done.returncode == 1:
        return False
    raise Unreadable(f"git rev-parse {rev}:{path}: {done.stderr.decode(errors='replace').strip()}")


def text_at(root: str, rev: str, path: str) -> Optional[str]:
    """The file as `rev` holds it, or None when `rev` has no such file."""
    if not exists_at(root, rev, path):
        return None
    done = git(root, "cat-file", "blob", f"{rev}:{path}")
    if done.returncode != 0:
        raise Unreadable(f"git cat-file blob {rev}:{path}: {done.stderr.decode(errors='replace').strip()}")
    try:
        return done.stdout.decode("utf-8")
    except UnicodeDecodeError:
        raise Unreadable(f"{rev}:{path}: not UTF-8")


def baselines_at(root: str, rev: str) -> List[str]:
    done = git(root, "ls-tree", "-r", "-z", "--full-tree", "--name-only", rev)
    if done.returncode != 0:
        raise Unreadable(f"git ls-tree {rev}: {done.stderr.decode(errors='replace').strip()}")
    names = done.stdout.decode("utf-8", errors="surrogateescape").split("\0")
    return sorted(n for n in names if n.endswith(SUFFIX))


def baselines_on_disk(root: str) -> List[str]:
    """The baselines of the work tree: tracked or new, not ignored (a file deleted on disk is read as gone later)."""
    done = git(root, "ls-files", "-z", "--cached", "--others", "--exclude-standard")
    if done.returncode != 0:
        raise Unreadable("git ls-files: " + done.stderr.decode(errors="replace").strip())
    names = done.stdout.decode("utf-8", errors="surrogateescape").split("\0")
    return sorted(set(n for n in names if n.endswith(SUFFIX)))


def text_on_disk(root: str, path: str) -> Optional[str]:
    import os

    full = os.path.join(root, path)
    if not os.path.exists(full):
        return None
    try:
        with open(full, encoding="utf-8", newline="") as f:
            return f.read()
    except (OSError, UnicodeDecodeError) as e:
        raise Unreadable(f"{path}: {e}")


class Result:
    def __init__(self) -> None:
        self.failures: List[str] = []
        self.notes: List[str] = []
        self.new_files: List[str] = []
        self.compared = 0
        self.hits_then = 0
        self.hits_now = 0


def compare(path: str, then: Rows, now: Rows, out: Result) -> None:
    out.compared += 1
    out.hits_then += sum(then.values())
    out.hits_now += sum(now.values())
    fell = 0
    for (file, needle), count in sorted(now.items()):
        before = then.get((file, needle))
        if before is None:
            out.failures.append(f"NEW ROW {path}: {file} [{needle}] {count} (the baseline had no such row: a baseline never gains a place)")
        elif count > before:
            out.failures.append(f"ROSE {path}: {file} [{needle}] {before} -> {count}")
        elif count < before:
            fell += 1
    gone = sum(1 for key in then if key not in now)
    if fell or gone:
        out.notes.append(f"{path}: {sum(then.values())} -> {sum(now.values())} hits ({fell} row(s) fell, {gone} gone)")


def run(root: str, green: str, worktree: bool, deny_new: bool) -> Tuple[int, Result]:
    out = Result()
    resolved = git(root, "rev-parse", "--verify", "--quiet", f"{green}^{{commit}}")
    if resolved.returncode != 0:
        raise Unreadable(f"{green!r} is no commit or tag of {root}")
    if worktree:
        names = baselines_on_disk(root)
        now_text = lambda p: text_on_disk(root, p)  # noqa: E731
    else:
        names = baselines_at(root, "HEAD")
        now_text = lambda p: text_at(root, "HEAD", p)  # noqa: E731
    for path in names:
        now = now_text(path)
        if now is None:
            continue  # tracked, deleted on disk: gone
        then = text_at(root, green, path)
        now_rows = parse(now, path)
        if then is None:
            out.new_files.append(f"NEW FILE {path}: {len(now_rows)} row(s), {sum(now_rows.values())} hit(s) (a new gate, or a table moved to a baseline: the commit says why this debt exists)")
            continue
        compare(path, parse(then, f"{green}:{path}"), now_rows, out)
    failed = bool(out.failures) or (deny_new and bool(out.new_files))
    return (1 if failed else 0), out


def main(argv: List[str]) -> int:
    ap = argparse.ArgumentParser(prog="gates_ratchet.py", description="the baselines of the source gates only fall")
    ap.add_argument("green_ref", help="the tag or commit of the last green run")
    ap.add_argument("--worktree", action="store_true", help="compare the files on disk, not HEAD's")
    ap.add_argument("--deny-new", action="store_true", help="a baseline file that did not exist at the ref fails")
    ap.add_argument("--root", default=None, help="a directory of the repository (default: the current one)")
    args = ap.parse_args(argv)
    try:
        root = toplevel(args.root)
        code, res = run(root, args.green_ref, args.worktree, args.deny_new)
    except Unreadable as e:
        print(f"gates_ratchet: {e}", file=sys.stderr)
        return 2
    for line in res.notes:
        print(line)
    for line in res.new_files:
        print(line)
    for line in res.failures:
        print(line)
    status = "FAIL" if code else "ok"
    print(f"gates_ratchet {status}: {res.compared} baseline(s) compared with {args.green_ref} ({res.hits_then} -> {res.hits_now} hit(s)), {len(res.failures)} row(s) rose or are new, {len(res.new_files)} new file(s)")
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
