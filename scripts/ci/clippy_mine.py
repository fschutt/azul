#!/usr/bin/env python3
"""clippy_mine.py <clippy.json> [<base ref>]: which clippy findings are THIS branch's.

    cargo clippy ... --message-format=json > clippy.json
    python3 scripts/ci/clippy_mine.py clippy.json FETCH_HEAD

A finding is FATAL when it stands on a line this branch added or changed (`git diff -U0 <base> HEAD`), or when its lint is not one
of the ones the base is already known to carry (BASE_LINTS). Every other finding is the base's: counted by lint and file, never
fatal. Exit 1 when anything is fatal. Standard library only.

Why: the base (master) is clippy-red for lines nobody on this branch wrote (the user's documentation rewrite of 2026-12-01:
`doc_markdown`, `too_long_first_doc_paragraph`, `missing_safety_doc`; master's `unused_qualifications` in layout/src/window.rs). A
gate that fails on them says nothing about the branch, and one that allows the lints everywhere lets the branch add its own: so
the lines the branch wrote are held to the whole lint set, and the rest of the tree to nothing it did not already carry.
"""
import json
import re
import subprocess
import sys
from collections import Counter

# The lints origin/master carries today in code this branch did not write.
BASE_LINTS = {
    "clippy::doc_markdown",
    "clippy::too_long_first_doc_paragraph",
    "clippy::missing_safety_doc",
    "unused_qualifications",
}


def added_lines(diff_text):
    """{path: [(first, last)]} of the lines the diff adds (`git diff -U0`)."""
    out = {}
    path = None
    for line in diff_text.split("\n"):
        if line.startswith("+++ "):
            path = line[4:].strip()
            path = path[2:] if path.startswith("b/") else None if path == "/dev/null" else path
            if path is not None:
                out.setdefault(path, [])
        elif line.startswith("@@") and path is not None:
            m = re.match(r"@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@", line)
            if m:
                first = int(m.group(1))
                count = int(m.group(2)) if m.group(2) is not None else 1
                if count > 0:
                    out[path].append((first, first + count - 1))
    return out


def findings(json_lines):
    """[(lint, level, path, line, rendered)] of every diagnostic with a primary span."""
    found = []
    for raw in json_lines:
        raw = raw.strip()
        if not raw.startswith("{"):
            continue
        try:
            item = json.loads(raw)
        except ValueError:
            continue
        if item.get("reason") != "compiler-message":
            continue
        msg = item.get("message") or {}
        level = msg.get("level")
        if level not in ("warning", "error"):
            continue
        spans = [s for s in msg.get("spans", []) if s.get("is_primary")]
        if not spans:
            continue
        code = (msg.get("code") or {}).get("code") or "(no lint name)"
        found.append((code, level, spans[0]["file_name"], spans[0]["line_start"], msg.get("rendered") or msg.get("message", "")))
    return found


def classify(found, added):
    fatal, base = [], []
    for lint, level, path, line, rendered in found:
        mine = any(first <= line <= last for first, last in added.get(path, []))
        if mine or lint not in BASE_LINTS:
            fatal.append((lint, level, path, line, rendered))
        else:
            base.append((lint, level, path, line, rendered))
    return fatal, base


def main(argv):
    if len(argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    base_ref = argv[2] if len(argv) > 2 else "FETCH_HEAD"
    with open(argv[1], encoding="utf-8", errors="replace") as fh:
        found = findings(fh)
    diff = subprocess.run(
        ["git", "diff", "-U0", "--no-color", base_ref, "HEAD", "--", "*.rs"], capture_output=True, text=True
    )
    if diff.returncode != 0:
        print(f"clippy_mine: cannot diff against {base_ref} ({diff.stderr.strip()[:200]}): every finding counts as this branch's")
        added = {}
        every = True
    else:
        added = added_lines(diff.stdout)
        every = False
    fatal, base = classify(found, added)
    if every:
        fatal, base = found, []
    # one finding is often reported once per target (lib, tests, ...): counted once
    seen = set()
    unique = []
    for f in fatal:
        key = (f[0], f[2], f[3])
        if key not in seen:
            seen.add(key)
            unique.append(f)
    print(f"clippy_mine: {len(found)} diagnostics: {len(unique)} fatal (on this branch's lines, or a lint the base does not carry), {len(base)} the base's")
    by = Counter((f[0], f[2]) for f in base)
    for (lint, path), n in sorted(by.items(), key=lambda kv: (kv[0][0], kv[0][1])):
        print(f"  base: {n:4d} x {lint} in {path}")
    for lint, level, path, line, rendered in unique[:60]:
        print(f"--- FATAL {level}: {lint} at {path}:{line}")
        print(rendered.rstrip())
    if len(unique) > 60:
        print(f"... and {len(unique) - 60} more")
    return 1 if unique else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
