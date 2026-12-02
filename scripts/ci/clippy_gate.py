#!/usr/bin/env python3
"""The verdict of a clippy run that is read as data, not as an exit code.

    cargo clippy --keep-going <packages> --all-targets --message-format json 2>/dev/null \
        | python3 scripts/ci/clippy_gate.py [--allow LINT[,LINT...]] [--report FILE]

Every finding of the run (a warning or an error of rustc or of clippy, once per file, line, lint and text however
many targets repeat it) is read from cargo's JSON stream. The exit status is 1 when a finding is NOT of an allowed
lint, with each such finding printed as `path:line: [lint] message`, and 0 when every finding is of an allowed lint.
That is the form of `cargo clippy -- -D warnings -A <the allowed lints>` with one difference: the findings of the
allowed lints are not thrown away. They are counted per lint and written, one `path:line lint` per line, to the report
file (`out/clippy-allowed.txt` by default), so that a reader can ask which of them stand on lines of HIS diff
(a lint that master is red for is no excuse for a new line that breaks it).
"""
import json
import os
import sys


def main(argv):
    allow = set()
    report = "out/clippy-allowed.txt"
    args = list(argv)
    while args:
        arg = args.pop(0)
        if arg == "--allow":
            allow.update(a.strip() for a in args.pop(0).split(",") if a.strip())
        elif arg == "--report":
            report = args.pop(0)
        else:
            print(f"unknown argument {arg}", file=sys.stderr)
            return 2
    # clippy's lints are named `clippy::name` in the JSON; accept the bare name too
    allow = {a if "::" in a else f"clippy::{a}" for a in allow}

    seen = set()
    refused = []
    allowed = {}
    allowed_lines = []
    messages = 0
    for raw in sys.stdin:
        raw = raw.strip()
        if not raw.startswith("{"):
            continue
        try:
            obj = json.loads(raw)
        except ValueError:
            continue
        if obj.get("reason") != "compiler-message":
            continue
        message = obj.get("message") or {}
        level = message.get("level")
        if level not in ("warning", "error"):
            continue
        code = (message.get("code") or {}).get("code")
        text = message.get("message", "")
        spans = [s for s in message.get("spans", []) if s.get("is_primary")]
        if code is None and not spans:
            # "N warnings emitted", "aborting due to N previous errors": a summary, not a finding
            continue
        where = f"{spans[0]['file_name']}:{spans[0]['line_start']}" if spans else "?"
        key = (where, code, text)
        if key in seen:
            continue
        seen.add(key)
        messages += 1
        lint = code or "error"
        if lint in allow:
            allowed[lint] = allowed.get(lint, 0) + 1
            allowed_lines.append(f"{where} {lint}")
        else:
            refused.append(f"{where}: [{lint}] {text}")

    os.makedirs(os.path.dirname(report) or ".", exist_ok=True)
    with open(report, "w") as out:
        out.write("\n".join(sorted(allowed_lines)) + ("\n" if allowed_lines else ""))
    print(f"clippy findings read: {messages} (allowed lints: {sum(allowed.values())}, others: {len(refused)})")
    for lint, count in sorted(allowed.items()):
        print(f"  allowed {lint}: {count} (listed in {report})")
    for line in refused:
        print(line)
    return 1 if refused else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
