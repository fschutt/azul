#!/usr/bin/env python3
"""Reads the state of azrun on standard input and says which system calls the kernel refused to apps and functions.

  curl -s --unix-socket /run/azrun/azrun.sock http://localhost/v1/state | python3 -I refused_calls.py

One line for each kind, for example `blog.example  call 101 ptrace  3 times`. Ends: 0 none was refused, 1 some were, 3 this is no state of azrun.
"""
import json
import sys


def refused(state):
    """(who, all, kinds) of every site and of the server functions."""
    found = [("the functions", state["functions_refused"])]
    found += [(name, site["refused"]) for name, site in sorted(state["sites"].items())]
    return [(who, counts["all"], counts["kinds"]) for who, counts in found]


def main():
    try:
        rows = refused(json.load(sys.stdin))
    except (ValueError, KeyError, TypeError, AttributeError) as why:
        print(f"this is no state of azrun: {why!r}")
        return 3
    for who, count, kinds in rows:
        for kind in kinds:
            print(f"{who}  {kind['kind']} {kind['number']} {kind['name'] or ''}  {kind['times']} times")
        # past 64 kinds only the sum grows
        rest = count - sum(kind["times"] for kind in kinds)
        if rest > 0:
            print(f"{who}  other kinds  {rest} times")
    return 1 if any(count > 0 for _, count, _ in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
