#!/usr/bin/env python3
"""The surface of a built Python extension: how many classes and members the module really has.

    python3 scripts/compile_time/pyapi_surface.py path/to/azul.so

Loads the module from the given file and counts its classes and the members each class defines itself
(methods, class constants, getters and setters), by the same kinds as pyapi_stats.py. It also reports whether
the Option, Vec, Slice and Result names are classes at all. The module must be importable on this machine, so
run it where the extension was built.
"""
import collections
import importlib.machinery
import importlib.util
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from pyapi_stats import kind_of  # noqa: E402


def load(path):
    loader = importlib.machinery.ExtensionFileLoader("azul", path)
    spec = importlib.util.spec_from_loader("azul", loader)
    mod = importlib.util.module_from_spec(spec)
    loader.exec_module(mod)
    return mod


def main():
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    mod = load(sys.argv[1])
    classes = collections.Counter()
    members = collections.Counter()
    for name in dir(mod):
        obj = getattr(mod, name)
        if not isinstance(obj, type) or name.startswith("_"):
            continue
        k = kind_of(name)
        classes[k] += 1
        members[k] += len([m for m in vars(obj) if not re.match(r"__(module|doc|dict|weakref|new|init|class_getitem)__$", m)])
    kinds = ["Option", "Vec", "Slice", "VecRef", "Result", "VecDestructor", "other"]
    print("%-14s %8s %8s" % ("kind", "classes", "members"))
    for k in kinds:
        print("%-14s %8d %8d" % (k, classes[k], members[k]))
    print("%-14s %8d %8d" % ("total", sum(classes.values()), sum(members.values())))
    return 0


if __name__ == "__main__":
    sys.exit(main())
