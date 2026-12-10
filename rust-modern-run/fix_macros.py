#!/usr/bin/env python3
"""fix_macros.py: the two macro bodies in azul-core that `cargo fix --edition` cannot rewrite (33 expansions, 33 errors in 2024).
`ref` and `ref mut` in a pattern that already matches through a reference are an error in 2024; the plain binding means the same.
Valid in 2021 too. Prints what it changed."""
import sys

EDITS = [
    ("core/src/compact.rs", "if let Some(ref mut msgs) = debug_messages {", "if let Some(msgs) = debug_messages {"),
    ("core/src/prop_cache.rs", "if let CssPropertyValue::Exact(ref inner) = $v {", "if let CssPropertyValue::Exact(inner) = $v {"),
]
bad = 0
for path, old, new in EDITS:
    s = open(path).read()
    n = s.count(old)
    if n != 1:
        print("fix_macros: %s: expected 1 site, found %d" % (path, n))
        bad += 1
        continue
    open(path, "w").write(s.replace(old, new))
    print("fix_macros: %s: 1 macro body changed" % path)
sys.exit(1 if bad else 0)
