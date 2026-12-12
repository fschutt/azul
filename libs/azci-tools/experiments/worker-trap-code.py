#!/usr/bin/env python3
"""worker-trap-code.py <module.wasm> <func:offset> ...: what is at a trap in a module that
has no name section. Names come from the imports and exports; for a function without one,
from its exported neighbours (the linker keeps each object file together), from the
names of the functions it calls, and from the strings it points at."""
import re
import sys

b = open(sys.argv[1], "rb").read()


def uleb(i):
    n = shift = 0
    while True:
        byte, i = b[i], i + 1
        n |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            return n, i


def sleb(i):
    n = shift = 0
    while True:
        byte, i = b[i], i + 1
        n |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            if byte & 64:
                n -= 1 << shift
            return n, i


def name(i):
    n, i = uleb(i)
    return b[i : i + n].decode("utf-8", "replace"), i + n


sections, i = {}, 8
while i < len(b):
    sid, i = b[i], i + 1
    size, i = uleb(i)
    sections.setdefault(sid, (i, size))
    i += size

imports = []  # names of the imported functions: they have the first indices
i, _ = sections[2]
count, i = uleb(i)
for _ in range(count):
    module, i = name(i)
    field, i = name(i)
    kind, i = b[i], i + 1
    if kind == 0:
        _, i = uleb(i)
        imports.append(f"{module}.{field}")
    elif kind == 1:  # table
        i += 1
        flags, i = uleb(i)
        _, i = uleb(i)
        if flags & 1:
            _, i = uleb(i)
    elif kind == 2:  # memory
        flags, i = uleb(i)
        _, i = uleb(i)
        if flags & 1:
            _, i = uleb(i)
    elif kind == 3:  # global
        i += 2
    elif kind == 4:  # tag
        i += 1
        _, i = uleb(i)

exports = {}
i, _ = sections[7]
count, i = uleb(i)
for _ in range(count):
    field, i = name(i)
    kind, i = b[i], i + 1
    index, i = uleb(i)
    if kind == 0:
        exports.setdefault(index, []).append(field)

bodies = {}
i, _ = sections[10]
count, i = uleb(i)
for n in range(count):
    size, i = uleb(i)
    bodies[len(imports) + n] = (i, i + size)
    i += size


def label(f):
    if f < len(imports):
        return imports[f]
    return exports[f][0] if f in exports else f"func[{f}]"


def calls(f):
    """The functions f calls. A byte scan: a rare false hit is possible."""
    start, end = bodies[f]
    found, i = [], start
    while i < end - 1:
        if b[i] in (0x10, 0x12):
            target, j = uleb(i + 1)
            if target < len(imports) + len(bodies) and (target < len(imports) or target in exports) and j <= end:
                if label(target) not in found:
                    found.append(label(target))
        i += 1
    return found


# data segments, to read the strings that constants point at
segments = []
i, _ = sections[11]
count, i = uleb(i)
for _ in range(count):
    flags, i = uleb(i)
    offset = None
    if flags == 0:
        while b[i] != 0x0B:
            if b[i] == 0x41:
                offset, i = sleb(i + 1)
            else:
                i += 1
        i += 1
    elif flags == 2:
        _, i = uleb(i)
        while b[i] != 0x0B:
            i += 1
        i += 1
    size, i = uleb(i)
    segments.append((offset, i, size))
print("data segments (address, size):", [(o, s) for o, _, s in segments])


def strings(f):
    """Readable strings in the data at the constants of f, for each way of placing a segment."""
    start, end = bodies[f]
    found = []
    i = start
    while i < end - 1:
        if b[i] == 0x41:
            value, j = sleb(i + 1)
            for offset, at, size in segments:
                rel = value - (offset or 0)
                if 0 < rel < size and b[at + rel - 1] == 0:
                    m = re.match(rb"[ -~]{6,90}\x00", b[at + rel : at + rel + 91])
                    if m:
                        text = m.group(0)[:-1].decode()
                        if text not in found:
                            found.append(text)
        i += 1
    return found


for arg in sys.argv[2:]:
    f, off = arg.split(":")
    f, off = int(f), int(off, 16)
    start, end = bodies[f]
    print(f"\n--- {label(f)}: bytes {start:#x}..{end:#x}, trap at {off:#x} ({off - start} into it)")
    near = [g for g in sorted(exports) if g >= len(imports)]
    before = [g for g in near if g < f][-6:]
    after = [g for g in near if g > f][:6]
    print("exports before:", ", ".join(f"{g}:{exports[g][0][:60]}" for g in before))
    print("exports after: ", ", ".join(f"{g}:{exports[g][0][:60]}" for g in after))
    print("calls:", ", ".join(calls(f))[:1500])
    print("strings:", " | ".join(strings(f))[:1200])
    print("bytes before the trap:", b[off - 24 : off].hex(" "), "| at it:", b[off : off + 8].hex(" "))
    call, n = bytearray([0x10]), f
    while True:
        call.append((n & 127) | (128 if n > 127 else 0))
        n >>= 7
        if not n:
            break
    callers = []
    for m in re.finditer(re.escape(bytes(call)), b):
        g = next((g for g, (s, e) in bodies.items() if s <= m.start() < e), None)
        if g is not None and g != f and g not in callers:
            callers.append(g)
    print("called from:", ", ".join(f"{g}:{label(g)[:60]}" for g in callers[:12]))
