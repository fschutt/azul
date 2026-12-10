#!/usr/bin/env python3
"""jsonsum.py OUT.tsv: read cargo's --message-format=json from stdin, write one TSV row per compiler diagnostic.

Columns: level, code (lint or error code), crate, file, line, machine_applicable (0/1), first line of the message.
Prints nothing to stdout; the caller prints the summary with sumtsv.py.
"""
import json
import sys

out = open(sys.argv[1], "w")


def crate_of(pkg):
    # "path+file:///home/runner/work/azul/azul/layout#azul-layout@0.0.22" or "azul-layout 0.0.22 (path+file://...)"
    if "#" in pkg:
        tail = pkg.split("#", 1)[1]
        return tail.split("@", 1)[0] if "@" in tail else pkg.rsplit("/", 1)[-1].split("#")[0]
    return pkg.split(" ", 1)[0]


def applicable(msg):
    stack = [msg]
    while stack:
        m = stack.pop()
        for s in m.get("spans", []):
            if s.get("suggestion_applicability") == "MachineApplicable":
                return 1
        stack.extend(m.get("children", []))
    return 0


n = 0
for line in sys.stdin:
    line = line.strip()
    if not line.startswith("{"):
        continue
    try:
        obj = json.loads(line)
    except ValueError:
        continue
    if obj.get("reason") != "compiler-message":
        continue
    msg = obj["message"]
    level = msg.get("level", "")
    if level not in ("warning", "error"):
        continue
    code = (msg.get("code") or {}).get("code", "")
    text = msg.get("message", "")
    if text.startswith("aborting due to") or "warning" in text and "emitted" in text:
        continue
    spans = [s for s in msg.get("spans", []) if s.get("is_primary")]
    f, ln = ("", 0)
    if spans:
        f, ln = spans[0]["file_name"], spans[0]["line_start"]
    out.write("\t".join([level, code, crate_of(obj.get("package_id", "")), f, str(ln), str(applicable(msg)), text.split("\n")[0][:110]]) + "\n")
    n += 1
out.close()
print("jsonsum: %d diagnostics -> %s" % (n, sys.argv[1]))
