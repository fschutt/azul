#!/usr/bin/env python3
"""worker-trap-wat.py <wasm-tools print --print-offsets output> <func:offset> ...

Shows the code at a trap of a module without a name section: the functions involved with
their calls named (imports and exports), the instructions before the trap, and who puts
those functions into the table to be called back."""
import re
import sys

lines = open(sys.argv[1]).read().split("\n")
names, types, funcs, order = {}, {}, {}, []
elem = ""
cur = None
for n, line in enumerate(lines):
    s = re.sub(r"\(;@[0-9a-f]+ *;\)", "", line).strip()
    if m := re.match(r'\(import "([^"]*)" "([^"]*)" \(func \(;(\d+);\)', s):
        names[int(m.group(3))] = f"{m.group(1)}.{m.group(2)}"
    elif m := re.match(r"\(type \(;(\d+);\) (.*)\)$", s):
        types[int(m.group(1))] = m.group(2)
    elif m := re.match(r'\(export "([^"]*)" \(func (\d+)\)', s):
        names.setdefault(int(m.group(2)), m.group(1))
    elif m := re.match(r"\(func \(;(\d+);\) \(type (\d+)\)", s):
        cur = int(m.group(1))
        funcs[cur] = {"type": int(m.group(2)), "lines": []}
    elif s.startswith("(elem "):
        elem, cur = s, None
    elif s.startswith(("(data ", "(export ", "(table ", "(global ")):
        cur = None
    if cur is not None:
        funcs[cur]["lines"].append(line)


def name(f):
    return names.get(f, f"func[{f}]")


def clean(line):
    line = line.replace("  ", " ").strip()
    return re.sub(r"\b(call|return_call) (\d+)", lambda m: f"{m.group(1)} {name(int(m.group(2)))[:80]}", line)


def calls(f):
    out = []
    for line in funcs[f]["lines"]:
        if m := re.search(r"\b(?:return_)?call (\d+)", line):
            c = name(int(m.group(1)))[:70]
            if c not in out:
                out.append(c)
    return out


table = {}
if m := re.match(r"\(elem \(;\d+;\) (.*?) func ([\d ]+)\)", elem):
    print("table segment at:", m.group(1))
    for k, f in enumerate(m.group(2).split()):
        table.setdefault(int(f), k)

shown = set()
for arg in sys.argv[2:]:
    f, off = arg.split(":")
    f, off = int(f), int(off, 16)
    body = funcs[f]["lines"]
    if f not in shown:
        shown.add(f)
        print(f"\n######## {name(f)}: type {types.get(funcs[f]['type'])}, {len(body)} lines, table slot {table.get(f)}")
        print("calls:", ", ".join(calls(f))[:1800])
        print("first lines:")
        for line in body[:30]:
            print("  ", clean(line)[:130])
    at = next((i for i, line in enumerate(body) if re.search(rf"\(;@{off:x} *;\)", line)), None)
    print(f"-- before the trap at {off:x}:" if at is not None else f"-- offset {off:x} not found")
    if at is not None:
        for line in body[max(0, at - 45) : at + 3]:
            print("  ", clean(line)[:130])
    callers = [g for g, d in funcs.items() if g != f and any(re.search(rf"\b(?:return_)?call {f}\b", l) for l in d["lines"])]
    print("called by:", ", ".join(name(g)[:60] for g in callers[:12]))

# Who takes the address of a trapping function: its table slot appears as a constant.
for f in sorted(shown):
    slot = table.get(f)
    if slot is None:
        continue
    base = 0 if "global.get" in elem.split(" func ")[0] else int(re.search(r"i32\.const (\d+)", elem).group(1))
    value = slot + base
    users = [g for g, d in funcs.items() if any(re.search(rf"i32\.const {value}\b", l) for l in d["lines"])]
    print(f"\n######## the slot of {name(f)} ({value}) is a constant in: {[name(g) for g in users][:12]}")
    for g in users[:6]:
        body = funcs[g]["lines"]
        for i, line in enumerate(body):
            if re.search(rf"i32\.const {value}\b", line):
                print(f"-- in {name(g)}:")
                for l in body[max(0, i - 6) : i + 14]:
                    print("  ", clean(l)[:130])
                break
        print("   it calls:", ", ".join(calls(g))[:900])
