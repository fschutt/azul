#!/usr/bin/env python3
"""The methods and accessors of the generated Python binding, one `Class.name` per line.

    python3 scripts/compile_time/pyapi_methods.py target/codegen/python_api.rs > methods.txt

A getter is `Class.get:field`, a setter `Class.set:field`. Two files made before and after a change compare
with `comm -23 before.txt after.txt` (what the change removed) and `comm -13` (what it added).
"""
import re
import sys


def main():
    names = set()
    cls = None
    for line in open(sys.argv[1], encoding="utf-8", errors="replace"):
        line = line.rstrip("\n")
        m = re.match(r"impl Az([A-Za-z0-9_]+) \{$", line)
        if m:
            cls = m.group(1)
            continue
        if line == "}":
            cls = None
            continue
        if cls is None:
            continue
        m = re.match(r"    fn ([A-Za-z_0-9]+)\(", line)
        if not m:
            continue
        name = m.group(1)
        if name.startswith("__get_"):
            name = "get:" + name[6:]
        elif name.startswith("__set_"):
            name = "set:" + name[6:]
        names.add(f"{cls}.{name}")
    for n in sorted(names):
        print(n)


if __name__ == "__main__":
    main()
