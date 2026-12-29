#!/usr/bin/env python3
"""left_branches.py: the branches ci-wip/* that somebody finished and nobody landed.

    left_branches.py [--days 3] [--base origin/master] [--remote origin] [--repo FOLDER]

A branch is in the list when its last commit is older than --days and a merge into the base would still add or change something. A branch whose
commits are in the base already is left out, also when they were landed one by one, or as one commit. For example:

    9 days    412 lines  ci-wip/n763                 Felix, 2026-12-20: fix(layout): a scrolled list keeps its first row
    5 days     18 lines  ci-wip/r2-WATCH   conflict  Felix, 2026-12-24: feat(azci): the clock of the watch

`conflict`: the base has changed the same lines since. The exit code is 0 with and without a branch in the list, and 2 when git cannot say it.
The nightly run needs the whole history (fetch-depth: 0): the clock of a shallow clone begins with its first commit.
"""
import argparse
import subprocess
import sys
import time


class GitError(Exception):
    """What git said, in one line."""


def git(repo, *args, may=(0,)):
    """(exit code, output) of git. `may`: the exit codes that are an answer."""
    try:
        done = subprocess.run(["git", "-C", repo, *args], stdin=subprocess.DEVNULL, capture_output=True, text=True, errors="replace", timeout=300)
    except FileNotFoundError:
        raise GitError("there is no git on this machine") from None
    except subprocess.TimeoutExpired:
        raise GitError(f"git {args[0]} did not end within 5 minutes") from None
    if done.returncode not in may:
        raise GitError(f"git {args[0]}: {(done.stderr.strip() or 'exit ' + str(done.returncode)).splitlines()[0][:300]}")
    return done.returncode, done.stdout


def lines_left(repo, base, branch):
    """(lines that a merge of the branch would add or take away, whether it conflicts)."""
    if not any(line.startswith("+") for line in git(repo, "cherry", base, branch)[1].splitlines()):
        return 0, False      # every commit is in the base, under this or another number
    code, out = git(repo, "merge-tree", "--write-tree", "--no-messages", base, branch, may=(0, 1))
    merged = out.splitlines()[0]
    total = 0
    for row in git(repo, "diff", "--numstat", base, merged)[1].splitlines():
        added, removed, _ = row.split("\t", 2)
        total += 1 if added == "-" else int(added) + int(removed)      # "-": a file that is no text
    return total, code == 1


def left(repo, base, remote, days, now):
    """[(age in days, lines, conflict, branch, who, day, subject)], the oldest first."""
    if git(repo, "rev-parse", "--is-shallow-repository")[1].strip() == "true":
        raise GitError("this clone has only a part of the history: fetch it with fetch-depth: 0")
    fields = "%(refname)%09%(committerdate:unix)%09%(committerdate:short)%09%(authorname)%09%(contents:subject)"
    found = []
    for row in git(repo, "for-each-ref", f"--format={fields}", f"refs/remotes/{remote}/ci-wip/")[1].splitlines():
        ref, when, day, who, subject = row.split("\t", 4)
        age = (now - int(when)) // 86400
        if age < days:
            continue
        lines, conflict = lines_left(repo, base, ref)
        if lines:
            found.append((age, lines, conflict, ref.removeprefix(f"refs/remotes/{remote}/"), who, day, subject))
    return sorted(found, key=lambda one: (-one[0], one[3]))


def main(argv, now=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--days", type=int, default=3)
    ap.add_argument("--base", default="origin/master")
    ap.add_argument("--remote", default="origin")
    ap.add_argument("--repo", default=".")
    args = ap.parse_args(argv)
    try:
        found = left(args.repo, args.base, args.remote, args.days, int(time.time()) if now is None else now)
    except GitError as e:
        print(f"left_branches: {e}", file=sys.stderr)
        return 2
    wide = max([len(one[3]) for one in found], default=0)
    for age, lines, conflict, branch, who, day, subject in found:
        print(f"{age:>3} days {lines:>6} lines  {branch:<{wide}}  {'conflict' if conflict else '        '}  {who}, {day}: {subject}")
    print(f"{len(found)} branches older than {args.days} days hold something that {args.base} does not have")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
