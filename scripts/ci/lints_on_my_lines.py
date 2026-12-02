#!/usr/bin/env python3
"""lints_on_my_lines.py <changes.diff> <clippy-short.txt>: the findings of a clippy run that sit on lines a change added.

    git diff -U0 <base> HEAD > changes.diff
    cargo clippy ... --message-format=short 2> clippy-short.txt
    python3 scripts/ci/lints_on_my_lines.py changes.diff clippy-short.txt

A tree can be red for lines nobody of a change wrote (a rewrite of the docs of every crate, a lint a newer toolchain adds), and a gate
that says only "red" cannot tell that from a finding in the new code. This reads the lines a unified diff (`-U0`) adds and keeps the
findings of the clippy run (`path:line:col: warning: message`, the short format) that point at one of them. Exit 0 when there is none,
1 when there is one (each is printed), 2 when an input cannot be read. Standard library only; the pure parts are tested in
scripts/ci/test_lints_on_my_lines.py.
"""
import re
import sys

HUNK = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")
FINDING = re.compile(r"^(?P<path>[^\s:][^:]*):(?P<line>\d+):(?P<col>\d+): (?P<level>warning|error)(?:\[[^\]]*\])?: (?P<message>.*)$")


def added_lines(diff):
    """{path: set of line numbers the diff adds} of a `git diff -U0` text."""
    added = {}
    path = None
    for line in diff.splitlines():
        if line.startswith("+++ "):
            name = line[4:].strip()
            path = None if name == "/dev/null" else (name[2:] if name.startswith("b/") else name)
            if path is not None:
                added.setdefault(path, set())
            continue
        match = HUNK.match(line)
        if match and path is not None:
            start = int(match.group(1))
            count = 1 if match.group(2) is None else int(match.group(2))
            added[path].update(range(start, start + count))
    return added


def findings(text):
    """[(path, line, level, message)] of the diagnostics of a `--message-format=short` run."""
    out = []
    for line in text.splitlines():
        match = FINDING.match(line)
        if match:
            out.append((match.group("path"), int(match.group("line")), match.group("level"), match.group("message")))
    return out


def on_added_lines(added, found):
    """The findings that point at a line the change added (a file the change did not touch has none)."""
    return [f for f in found if f[1] in added.get(f[0], ())]


def main(argv):
    if len(argv) != 2:
        print(__doc__)
        return 2
    try:
        diff = open(argv[0], encoding="utf-8", errors="replace").read()
        text = open(argv[1], encoding="utf-8", errors="replace").read()
    except OSError as e:
        print(f"cannot read an input: {e}")
        return 2
    added = added_lines(diff)
    found = findings(text)
    mine = on_added_lines(added, found)
    seen = set()
    unique = []
    for item in mine:
        if item not in seen:
            seen.add(item)
            unique.append(item)
    print(f"{len(found)} finding(s) in all, {len(set(found))} different; {sum(len(v) for v in added.values())} line(s) added in {len(added)} file(s); "
          f"{len(unique)} finding(s) on added lines")
    for path, line, level, message in unique:
        print(f"{path}:{line}: {level}: {message}")
    return 1 if unique else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
