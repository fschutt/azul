#!/usr/bin/env python3
"""Every test script of this repository runs in a line of scripts/ci/own_gates.txt, or says in scripts/ci/test_files_left.txt who runs it.

  python3 scripts/ci/test_files_gate.py          one line for each test script that nobody runs
  python3 scripts/ci/test_files_gate.py --list   each test script with the gate that runs it

Example: scripts/test_release_page.py was written together with the page, and somebody ran it that day. No gate had its name, so the page could change and
the test stayed on the disk, green for whoever read about it and run by nobody.

A test script is a file that git knows and whose name says it: test_NAME.py, test-NAME.sh, NAME_test.py, NAME-test.sh, NAME.test.js, NAME.test.mjs. The tests
of the Rust packages have a gate of their own (tests_run_gate.py).

A line of own_gates.txt runs a script when it names it: with its path, with a pattern (`scripts/ci/test_*.py`), with `$t` of a `for t in a b` in the same line,
or with `unittest discover -s FOLDER -p NAME`. A script that another program starts, or that needs a phone or a window, has a line in test_files_left.txt:
`path | why no gate runs it | who runs it, and when`. The path may be a pattern. A line that fits no script, or only scripts that a gate runs, is red as well.

It does not see a script whose name does not say that it is a test, and it does not look whether the line runs only a part of the script.

Exit 0: every script runs or has a line. 1: at least one does not. 3: this could not be judged. Standard library only."""

import fnmatch
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
GATES = "scripts/ci/own_gates.txt"
LEFT = "scripts/ci/test_files_left.txt"
IS_TEST = re.compile(r"(?:^|/)(?:test[_-][^/]*\.(?:py|sh)|[^/]*[_-]test\.(?:py|sh)|[^/]*\.test\.m?js)$")
# what can stand in a path; `$` for the variable of a loop
WORD = re.compile(r"[\w@.+*?/$-]+")
LOOP = re.compile(r"\bfor (\w+) in ([^;]+);")
DISCOVER = re.compile(r"\bdiscover -s (\S+) -p (\S+)")


class CannotJudge(Exception):
    """A list does not read. Exit 3 and never "all of them run"."""


def rows(text, columns, name):
    """The lines of a list as tuples, without the comments."""
    found = []
    for number, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        row = tuple(part.strip() for part in line.split(" | ", columns - 1))
        if len(row) != columns or not all(row):
            raise CannotJudge(f"{name}:{number}: not `{' | '.join(['...'] * columns)}`: {line[:80]}")
        found.append(row)
    return found


def patterns(command):
    """The paths that a command names. A path is taken as a pattern: `scripts/ci/test_*.py` fits all of them."""
    loops = {}
    for name, values in LOOP.findall(command):  # two loops of one line may use the same name
        loops.setdefault(name, []).extend(values.split())
    found = {f"{folder}/{name}" for folder, name in DISCOVER.findall(command.replace('"', " ").replace("'", " "))}
    for word in WORD.findall(command):
        words = [word]
        for name, values in loops.items():
            words = [one.replace(f"${name}", value) for one in words for value in (values if f"${name}" in one else [""])]
        found.update(words)
    return {one.removeprefix("./") for one in found if "/" in one}


def fits(path, pattern):
    """`*` stays inside a folder, as in the shell."""
    return path.count("/") == pattern.count("/") and fnmatch.fnmatchcase(path, pattern)


def judge(files, gates, left):
    """(which gate runs a script, what is wrong)."""
    tests = [path for path in files if IS_TEST.search(path)]
    if not tests:
        raise CannotJudge("git names no test script at all")
    named = [(gate, patterns(command)) for gate, command in gates]
    runs = {path: gate for path in tests for gate, words in reversed(named) if any(fits(path, word) for word in words)}
    wrong, waits = [], [path for path in tests if path not in runs]
    for pattern, _, _ in left:
        fitting = [path for path in tests if fits(path, pattern)]
        if not fitting:
            wrong.append(f"{LEFT}: {pattern}: there is no such test script")
        elif all(path in runs for path in fitting):
            wrong.append(f"{LEFT}: {pattern}: the gate {runs[fitting[0]]} runs it, so the line goes")
    for path in waits:
        if not any(fits(path, pattern) for pattern, _, _ in left):
            wrong.append(f"{path}: no line of {GATES} runs it")
    return runs, wrong


def main():
    if sys.argv[1:] not in ([], ["--list"]):
        print(__doc__, file=sys.stderr)
        return 3
    try:
        files = subprocess.run(["git", "-C", str(ROOT), "ls-files", "-z"], check=True, capture_output=True, text=True).stdout.split("\0")
        gates = rows((ROOT / GATES).read_text(encoding="utf-8"), 2, GATES)
        left = rows((ROOT / LEFT).read_text(encoding="utf-8"), 3, LEFT)
        runs, wrong = judge(files, gates, left)
    except (CannotJudge, OSError, subprocess.CalledProcessError) as why:
        print(f"test files: cannot judge: {why}", file=sys.stderr)
        return 3
    if sys.argv[1:]:
        for path in sorted(runs):
            print(f"{path} | {runs[path]}")
    for one in wrong:
        print(one)
    if wrong:
        print(f"\nA script goes into a line of {GATES}. One that needs a phone or a window, or that another program starts, goes into {LEFT}.")
        return 1
    print(f"test files: {len(runs)} run in a gate, {len(left)} lines say who runs the others")
    return 0


if __name__ == "__main__":
    sys.exit(main())
