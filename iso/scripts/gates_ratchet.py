#!/usr/bin/env python3
"""gates_ratchet.py - the baselines of the source gates only fall (ARCH29 C3a; X-DELTA-STRUCT-KIT-2).

    python3 scripts/gates_ratchet.py <green-ref>                 compare HEAD's baselines with <green-ref>'s
    python3 scripts/gates_ratchet.py <green-ref> --worktree      compare the files on disk instead of HEAD
    python3 scripts/gates_ratchet.py <green-ref> --allow-new P   the baseline file P, new since <green-ref>, may stand (repeatable)
    python3 scripts/gates_ratchet.py <green-ref> --root DIR      the repository (default: the one the current directory is in)

A baseline is the generated debt of one source gate (`<gate>.baseline.tsv`, rows `file<TAB>needle<TAB>count`, written
by GATE_BASELINE=write|init of azlin_proto::pins::gate::kit, which lowers a row and never raises one). The tool cannot
raise a count; this script is the other half, the one that sees a hand edit: every tracked `*.baseline.tsv` is compared
row by row with its copy at <green-ref> (the tag or commit of the last green run: the coordinator makes the tag
`gates-green-<date>` after a green run of the suites, see docs/TESTING.md), and

  * a count that is higher than at <green-ref>                                          ROSE
  * a row (file and needle) that is new in a baseline that already existed              NEW ROW
  * a baseline file that did not exist at <green-ref>, unless --allow-new names it      NEW FILE
  * a baseline that a gate still names and that is not there                            GONE / MISSING
  * an --allow-new that names no new baseline file                                      STALE

fail the run (exit 1, one line each). A row that fell or went away is reported and is fine.

A new baseline file is a new gate, or a table moved from `Allow::exactly`: the one way to a baseline that starts at
today's counts, so it is the one place a raised count can hide (a baseline renamed with raised rows is a new file; a
baseline deleted in one commit and written again by GATE_BASELINE=init in the next is one too, and against <green-ref>
a ROSE). It therefore fails by default, and `--allow-new <path>` is the explicit word that the commit which made the
file says why that debt exists and that its counts are the old table's (the coordinator passes it after reading the
commit; the tag made after the next green run holds the file and makes the word stale). `--deny-new` is the default
now and is accepted, and ignored, for the callers that still pass it.

A baseline deleted since <green-ref> is fine when no gate names it any more (the gate's violations are gone, and
the gate went with the file). A gate names its debt as `Debt::Baseline(<path>)`, the path a string literal that
ends in .baseline.tsv beside it: while one does, the baseline must be there, because `GATE_BASELINE=init` would
write a deleted one again at the code's counts, and the Rust gate fails on it too (the script says so without
running cargo). Exit 2: the ref is unknown, a baseline cannot be read or is malformed.

There is no global sum: two lanes never edit the same number, and the ratchet against drift is git, not a constant.
The format is the kit's (`iso/scripts/gates_ratchet.golden.tsv` is one canonical file that the kit's test renders byte
for byte and that test_gates_ratchet.py parses): comment lines `#`, the header, then rows; a count is a positive decimal
without a sign or a leading zero; no blank line, no row twice.
"""
from __future__ import annotations

import argparse
import os
import re
import subprocess
import sys
from typing import Dict, List, Optional, Sequence, Tuple

HEADER = "file\tneedle\tcount"
SUFFIX = ".baseline.tsv"
# a gate names its baseline with this, and the path is a string literal beside it
GATE_MARK = "Debt::Baseline"
LITERAL = re.compile(r'"([^"\\\n]*' + re.escape(SUFFIX) + r')"')
# the kit's own tests make scratch repositories with baselines of their own: they are no gates
NOT_GATES = ("/pins/gate/kit/", "iso/target/")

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
    full = os.path.join(root, path)
    if not os.path.exists(full):
        return None
    try:
        with open(full, encoding="utf-8", newline="") as f:
            return f.read()
    except (OSError, UnicodeDecodeError) as e:
        raise Unreadable(f"{path}: {e}")


def named_baselines(root: str, worktree: bool) -> Dict[str, str]:
    """The baselines the source gates name, as path -> `file:line` of the first place that names it.

    A gate names its debt as `Debt::Baseline(<path>)`; the path is a string literal that ends in .baseline.tsv
    in the same file (a const beside the gate is the usual spelling). Comment lines name nothing, and neither
    do the kit's own tests (scratch repositories)."""
    if worktree:
        done = git(root, "grep", "-I", "-l", "-z", "--untracked", "-F", "-e", GATE_MARK, "--", "*.rs")
    else:
        done = git(root, "grep", "-I", "-l", "-z", "-F", "-e", GATE_MARK, "HEAD", "--", "*.rs")
    if done.returncode not in (0, 1):  # 1 is "no file holds it"
        raise Unreadable("git grep: " + done.stderr.decode(errors="replace").strip())
    named: Dict[str, str] = {}
    for entry in sorted(done.stdout.decode("utf-8", errors="surrogateescape").split("\0")):
        if not entry:
            continue
        path = entry[len("HEAD:"):] if not worktree and entry.startswith("HEAD:") else entry
        if any(part in "/" + path for part in NOT_GATES):
            continue
        text = text_on_disk(root, path) if worktree else text_at(root, "HEAD", path)
        if text is None:
            continue
        for n, line in enumerate(lines_of(text), 1):
            if line.lstrip().startswith("//"):
                continue
            for found in LITERAL.finditer(line):
                named.setdefault(normal(found.group(1)), f"{path}:{n}")
    return named


def normal(path: str) -> str:
    """A path from the repository's root, `/`-separated, without a leading `./`."""
    path = path.replace("\\", "/")
    while path.startswith("./"):
        path = path[2:]
    return path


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


def run(root: str, green: str, worktree: bool, allow_new: Sequence[str] = ()) -> Tuple[int, Result]:
    out = Result()
    resolved = git(root, "rev-parse", "--verify", "--quiet", f"{green}^{{commit}}")
    if resolved.returncode != 0:
        raise Unreadable(f"{green!r} is no commit or tag of {root}")
    here = "the work tree" if worktree else "HEAD"
    if worktree:
        names = baselines_on_disk(root)
        now_text = lambda p: text_on_disk(root, p)  # noqa: E731
    else:
        names = baselines_at(root, "HEAD")
        now_text = lambda p: text_at(root, "HEAD", p)  # noqa: E731
    named = named_baselines(root, worktree)
    allowed = {normal(p) for p in allow_new}
    then_names = set(baselines_at(root, green))
    present = set()
    for path in names:
        now = now_text(path)
        if now is None:
            continue  # tracked, deleted on disk: gone
        present.add(path)
        then = text_at(root, green, path)
        now_rows = parse(now, path)
        if then is None:
            out.new_files.append(path)
            if path not in allowed:
                out.failures.append(
                    f"NEW FILE {path}: {len(now_rows)} row(s), {sum(now_rows.values())} hit(s) that {green} had no baseline for "
                    "(a new gate, or a table moved from Allow::exactly, is the one place a raised count can hide: the commit that made it "
                    f"must say why this debt exists and that the counts are the old table's, and then `--allow-new {path}` lets it stand)"
                )
            continue
        compare(path, parse(then, f"{green}:{path}"), now_rows, out)
    for path in sorted(allowed - set(out.new_files)):
        out.failures.append(
            f"STALE --allow-new {path}: {here} has no new baseline file of that name (it is not a baseline, it existed at {green}, or it is gone): "
            "an allowance nothing uses is a hole, drop it"
        )
    for path in sorted(then_names | set(named)):
        if path in present:
            continue
        where = named.get(path)
        if where is None:
            out.notes.append(f"{path}: deleted since {green} (no gate names it any more)")
            continue
        kind, was = ("GONE", f"it was in {green}") if path in then_names else ("MISSING", f"{green} had none either")
        out.failures.append(
            f"{kind} {path}: {where} names it as its Debt::Baseline and {here} has no such file ({was}): a deleted baseline "
            "is no paid debt, GATE_BASELINE=init would write it again at the code's counts, and the Rust gate fails on it too"
        )
    return (1 if out.failures else 0), out


def main(argv: List[str]) -> int:
    ap = argparse.ArgumentParser(prog="gates_ratchet.py", description="the baselines of the source gates only fall")
    ap.add_argument("green_ref", help="the tag or commit of the last green run (gates-green-<date>)")
    ap.add_argument("--worktree", action="store_true", help="compare the files on disk, not HEAD's")
    ap.add_argument("--allow-new", action="append", default=[], metavar="PATH",
                    help="the baseline file PATH (from the repository's root) did not exist at the ref and may stand: its commit says why; repeatable")
    ap.add_argument("--deny-new", action="store_true", help="accepted and ignored: a new baseline file fails by default")
    ap.add_argument("--root", default=None, help="a directory of the repository (default: the current one)")
    args = ap.parse_args(argv)
    try:
        root = toplevel(args.root)
        code, res = run(root, args.green_ref, args.worktree, args.allow_new)
    except Unreadable as e:
        print(f"gates_ratchet: {e}", file=sys.stderr)
        return 2
    for line in res.notes:
        print(line)
    for line in res.failures:
        print(line)
    status = "FAIL" if code else "ok"
    print(f"gates_ratchet {status}: {res.compared} baseline(s) compared with {args.green_ref} ({res.hits_then} -> {res.hits_now} hit(s)), {len(res.failures)} failure(s), {len(res.new_files)} new file(s)")
    return code


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
