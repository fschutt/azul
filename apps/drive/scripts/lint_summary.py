#!/usr/bin/env python3
"""Summarises the output of `cargo check` / `cargo clippy --message-format json` for one app.

    python3 examples/azul-drive/scripts/lint_summary.py <cargo.json> [path prefix of the app's files]

Prints the number of findings that point into the app's own files (default `examples/azul-drive/`), the count per lint, and one
line per finding (`file:line:col level code message`), so that a run's log says what to fix without the compiler's long text. Findings in
other crates (the path dependencies are `--no-deps`) are listed apart, after the app's own. Exit status: 1 when there is a finding in the
app's files (the lint gate is `-D warnings`), 0 otherwise.
"""
import collections
import json
import sys


def main(argv):
    path = argv[1]
    root = argv[2] if len(argv) > 2 else "examples/azul-drive/"
    own = []
    foreign = []
    with open(path, encoding="utf-8", errors="replace") as handle:
        for line in handle:
            try:
                item = json.loads(line)
            except ValueError:
                continue
            if item.get("reason") != "compiler-message":
                continue
            message = item["message"]
            if message.get("level") not in ("warning", "error"):
                continue
            if message["message"].startswith("aborting due to") or "warning emitted" in message["message"] or "warnings emitted" in message["message"]:
                continue
            spans = [s for s in message.get("spans", []) if s.get("is_primary")]
            if not spans:
                continue
            span = spans[0]
            code = (message.get("code") or {}).get("code") or "-"
            entry = (span["file_name"], span["line_start"], span["column_start"], code, message["message"].split("\n")[0])
            if span["file_name"].startswith(root):
                own.append(entry)
            else:
                foreign.append((message["level"],) + entry)
    own = sorted(set(own))
    per_code = collections.Counter(entry[3] for entry in own)
    per_file = collections.Counter(entry[0] for entry in own)
    foreign = sorted(set(foreign))
    print(f"{len(own)} findings in {root} ({len(foreign)} in other crates, listed last)")
    for code, count in per_code.most_common():
        print(f"  {count:5d}  {code}")
    print("by file:")
    for name, count in per_file.most_common(40):
        print(f"  {count:5d}  {name}")
    print("findings:")
    for name, line, column, code, text in own:
        print(f"{name}:{line}:{column} {code} {text[:150]}")
    if foreign:
        print("in other crates:")
        for level, name, line, column, code, text in foreign[:60]:
            print(f"{name}:{line}:{column} {level} {code} {text[:150]}")
    return 1 if own else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
