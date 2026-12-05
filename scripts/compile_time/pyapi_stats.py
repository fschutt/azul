#!/usr/bin/env python3
"""Size of the generated Python binding, by kind of class.

    python3 scripts/compile_time/pyapi_stats.py target/codegen/python_api.rs [--excerpt Name,Name] [--names]

Reads the file `azul-doc codegen all` writes for the Python extension and prints:

  * the lines of the whole file and of each section,
  * the number of pyclass types, `#[pymethods]` blocks and methods,
  * the same numbers per kind of class: Option, Vec, Slice (`...VecSlice`), borrowed slice (`...VecRef`),
    Result, Vec destructor and every other class.

The kind comes from the class name, the way api.json names the C-ABI collections.
--excerpt prints every top-level item that belongs to the named classes. --names lists the classes per kind.
"""
import argparse
import collections
import re
import sys

SECTIONS = [
    "GENERATED C-API TYPES",
    "AUTO-GENERATED PYTHON PATCHES",
    "STRUCT DEFINITIONS",
    "ENUM DEFINITIONS",
    "MONOMORPHIZED GENERIC ALIASES",
    "CLONE IMPLEMENTATIONS",
    "DEBUG IMPLEMENTATIONS",
    "PYMETHODS IMPLEMENTATIONS",
    "MODULE REGISTRATION",
]


def kind_of(name):
    if name.endswith("VecDestructor") or name.endswith("VecDestructorType"):
        return "VecDestructor"
    if name.endswith("VecRefMut") or name.endswith("VecRef"):
        return "VecRef"
    if name.endswith("VecSlice"):
        return "Slice"
    if name.endswith("Vec"):
        return "Vec"
    if re.match(r"Option[A-Z0-9]", name):
        return "Option"
    if re.match(r"Result[A-Z0-9]", name):
        return "Result"
    return "other"


ITEM_START = re.compile(r"^(#\[|impl\b|pub struct\b|struct\b|pub enum\b|enum\b|pub fn\b|fn\b|extern\b|unsafe impl\b)")
CLASS_TOKEN = re.compile(r"\bAz([A-Za-z0-9_]+)")


def split_items(lines):
    """Top-level items of the generated module: a run of attribute lines, then the item up to its closing `}` at column 0."""
    items = []
    i, n = 0, len(lines)
    while i < n:
        line = lines[i]
        if not line.strip() or line.startswith("//"):
            i += 1
            continue
        start = i
        # attributes and doc comments belong to the item that follows
        while i < n and (lines[i].startswith("#[") or lines[i].startswith("///")) and not lines[i].rstrip().endswith("{"):
            i += 1
        head = i
        if i >= n:
            break
        # the item ends at a line that is exactly `}` or ends the statement on the same line
        depth_line = lines[i]
        if depth_line.rstrip().endswith(";") or (depth_line.rstrip().endswith("}") and depth_line.count("{") == depth_line.count("}")):
            i += 1
        else:
            j = i
            while j < n and lines[j] != "}" and not lines[j].startswith("}"):
                j += 1
            i = j + 1
        items.append((start, i, head))
    return items


def class_of_item(lines, start, head):
    text = lines[head]
    if text.startswith("impl") and " for " in text:
        text = text.split(" for ", 1)[1]
    m = CLASS_TOKEN.search(text)
    return m.group(1) if m else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("path")
    ap.add_argument("--excerpt", default="")
    ap.add_argument("--names", action="store_true")
    args = ap.parse_args()

    lines = open(args.path, encoding="utf-8", errors="replace").read().split("\n")
    print("file %s: %d lines" % (args.path, len(lines)))

    # sections by their banner comments
    marks = []
    for idx, l in enumerate(lines):
        for s in SECTIONS:
            if l.startswith("// " + s):
                marks.append((idx, s))
    marks.append((len(lines), "end"))
    print("\nsections (lines):")
    for (a, s), (b, _) in zip(marks, marks[1:]):
        print("  %-34s %8d" % (s, b - a))

    # pyclass and method counts, per kind of class
    pyclass = collections.Counter()
    pymethods_blocks = collections.Counter()
    methods = collections.Counter()
    getters = collections.Counter()
    method_lines = collections.Counter()
    all_names = collections.defaultdict(set)

    cur = None
    cur_start = 0
    in_block = False
    for idx, l in enumerate(lines):
        m = re.match(r'#\[pyclass\(name = "([A-Za-z0-9_]+)"', l)
        if m:
            k = kind_of(m.group(1))
            pyclass[k] += 1
            all_names[k].add(m.group(1))
        if l == "#[pymethods]":
            mm = re.match(r"impl Az([A-Za-z0-9_]+) \{", lines[idx + 1]) if idx + 1 < len(lines) else None
            cur = kind_of(mm.group(1)) if mm else "other"
            cur_start = idx
            in_block = True
            pymethods_blocks[cur] += 1
            continue
        if in_block:
            if l == "}":
                method_lines[cur] += idx - cur_start + 1
                in_block = False
                continue
            if re.match(r"    fn [A-Za-z_0-9]+\(", l):
                methods[cur] += 1
            elif re.match(r"    #\[getter\(", l) or re.match(r"    #\[setter\(", l):
                getters[cur] += 1

    kinds = ["Option", "Vec", "Slice", "VecRef", "Result", "VecDestructor", "other"]
    print("\nper kind of class:")
    print("  %-14s %8s %9s %8s %9s %12s" % ("kind", "pyclass", "pymethods", "methods", "get/set", "method lines"))
    for k in kinds:
        print("  %-14s %8d %9d %8d %9d %12d" % (k, pyclass[k], pymethods_blocks[k], methods[k], getters[k], method_lines[k]))
    tot = lambda c: sum(c[k] for k in kinds)
    print("  %-14s %8d %9d %8d %9d %12d" % ("total", tot(pyclass), tot(pymethods_blocks), tot(methods), tot(getters), tot(method_lines)))
    wrapped = [k for k in kinds if k not in ("other", "VecDestructor")]
    w_methods = sum(methods[k] + getters[k] for k in wrapped)
    all_methods = tot(methods) + tot(getters)
    if all_methods:
        print("\nOption, Vec, Slice, VecRef and Result: %d of %d methods and accessors (%.1f percent), %d of %d pyclass types" % (
            w_methods, all_methods, 100.0 * w_methods / all_methods, sum(pyclass[k] for k in wrapped), tot(pyclass)))

    # lines of the wrapper items (struct, From, Clone, Debug, pymethods) per kind
    items = split_items(lines)
    per_kind = collections.Counter()
    for start, end, head in items:
        # only the wrapper part: from the struct definitions on
        if start < (marks[2][0] if len(marks) > 2 else 0):
            continue
        c = class_of_item(lines, start, head)
        if c:
            per_kind[kind_of(c)] += end - start
    print("\nlines of wrapper items per kind (struct, From, Clone, Debug, pymethods):")
    for k in kinds:
        print("  %-14s %8d" % (k, per_kind[k]))

    if args.names:
        for k in kinds:
            print("\n%s (%d): %s" % (k, len(all_names[k]), " ".join(sorted(all_names[k]))))

    wanted = [w for w in args.excerpt.split(",") if w]
    if wanted:
        print("\n===== excerpts =====")
        for w in wanted:
            print("\n----- %s -----" % w)
            for start, end, head in items:
                if start < (marks[2][0] if len(marks) > 2 else 0):
                    continue
                if class_of_item(lines, start, head) == w:
                    print("\n".join(lines[start:end]))
                    print()


if __name__ == "__main__":
    sys.exit(main())
