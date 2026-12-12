#!/usr/bin/env python3
"""The account network of a replay without the hosted macOS runners: the node `gh-mac`, the pool `gh-mac` and the spans in which other
jobs held its slots are left out. With `plan --skip-unrunnable` a job that needs macOS is then not placed and does not count, and the
jobs that wait for it are not held back. The hosted Linux and Windows runners, the pool `gh` and its spans stay.

    python3 -I nomac_network.py <in.toml> <out.toml>
"""
import re
import sys


def main(argv):
    text = open(argv[1]).read()
    parts = re.split(r"(?m)^(?=\[)", text)
    kept = []
    for part in parts:
        if part.startswith("[[node]]") and re.search(r'(?m)^os = "macos"', part):
            continue
        if part.startswith("[pool.gh-mac]"):
            continue
        if part.startswith("[busy]"):
            part = "".join(line for line in part.splitlines(True) if not line.startswith("gh-mac"))
        kept.append(part)
    with open(argv[2], "w") as out:
        out.write("# Without the hosted macOS runners. Made by nomac_network.py.\n")
        out.write("".join(kept))


main(sys.argv)
