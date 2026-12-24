#!/usr/bin/env python3
"""mend.py IN OUT: the program of the package wasmer/edgejs with two faults of its C library mended.

The package comes as a finished program: its C library (wasix-libc before the changes named below) is inside it. The two changes are those that the C library of
our own tools has in its sources; here they are made in the machine code of the two functions, because the package is not built by us.

1. A relative name is made whole in one buffer that all threads share (`make_absolute` in libc-bottom-half/sources/chdir.c). While one thread of node opens
   `a/b`, another one that looks at `c/d` puts its name there: node made files under the wrong name and said nothing. Now each call has a buffer of its own and
   frees it at its end, as in https://github.com/wasix-org/wasix-libc/pull/145 (wasix-libc/patches/0025, 0026).
2. The library calls the action 0 (default) and 1 (ignore) of a signal as if it was a function, and so the engine does not send SIGCHLD to a program that does not
   say that it can take it. The event loop of node then sleeps until its next timer when a child process ends. Now a signal that is ignored, by the program or by
   its default action, does nothing, and the program exports `__wasix_signal_defaults_safe` (wasix-libc/patches/0013).

Each place is searched by its instructions, with the addresses left open. A place that is not there exactly once ends the script: this is not the program it knows.
"""
import re
import sys

I32 = b"\x7f"


def leb(n):
    out = b""
    while True:
        byte, n = n & 127, n >> 7
        if not n:
            return out + bytes([byte])
        out += bytes([byte | 128])


def sleb(n):
    out = b""
    while True:
        byte, n = n & 127, n >> 7
        if (n == 0 and not byte & 64) or (n == -1 and byte & 64):
            return out + bytes([byte])
        out += bytes([byte | 128])


def read_leb(data, at):
    value = shift = 0
    while True:
        byte = data[at]
        at += 1
        value |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            return value, at


def sections(data):
    at = 8
    while at < len(data):
        size, start = read_leb(data, at + 1)
        yield data[at], data[start:start + size]
        at = start + size


def entries(body):
    """The functions of the code section."""
    count, at = read_leb(body, 0)
    for _ in range(count):
        size, start = read_leb(body, at)
        yield body[start:start + size]
        at = start + size


def pattern(text):
    """Bytes in hex; {name} is a number of any length, and the same name later is the same number."""
    out, seen = b"", set()
    for word in text.split():
        if word.startswith("{"):
            name = word[1:-1].encode()
            out += b"(?P=" + name + b")" if name in seen else b"(?P<" + name + rb">[\x80-\xff]{0,4}[\x00-\x7f])"
            seen.add(name)
        else:
            out += re.escape(bytes.fromhex(word))
    return re.compile(out, re.S)


def once(body, text, what, known=None):
    found = [m for m in pattern(text).finditer(body) if all(m.groupdict().get(k, v) == v for k, v in (known or {}).items())]
    if len(found) != 1:
        sys.exit(f"mend.py: {what} is there {len(found)} times and not once: this is not the program that the script knows")
    return found[0]


def filled(text, known):
    return b"".join(known[word[1:-1]] if word.startswith("{") else bytes.fromhex(word) for word in text.split())


# The two programs of the registry (node on V8, node on QuickJS) hold the same two functions, put together by the compiler in two ways.
# "places": what is there, and what takes its place; {mine} is the number of the new variable, which holds the buffer of this call.
LOOKUPS = [
    {
        "start": "41 {buffer} 28 02 00 21 04 41 {folder} 28 02 00 22 06 10 {strlen}",
        "variables": (4, 14),
        "free": "04 40 20 06 10 {free} 0b 41 {ours} 41 01 3a 00 00",
        "places": [
            ("41 {buffer} 28 02 00 21 04 41 {folder}", "41 00 21 04 41 {folder}"),
            ("41 {length} 28 02 00 4b 04 40", "41 00 4b 04 40"),
            ("41 {length} 20 0c 36 02 00 41 {buffer} 20 04 36 02 00", "20 04 21 {mine}"),
            ("41 {buffer} 28 02 00 21 04 20 05", "20 {mine} 21 04 20 05"),
            ("41 {buffer} 28 02 00 22 00 0d 01", "20 {mine} 22 00 0d 01"),
        ],
        "end": "20 08 41 80 02 6a 24 00 20 00 0b",
        "uses": ("41 {}",),
    },
    {
        "start": "41 00 28 02 {buffer} 21 06 02 40 41 00 28 02 {folder} 22 07 10 {strlen}",
        "variables": (5, 7),
        "free": "45 0d 00 20 07 10 {free} 0b 41 00 41 01 3a 00 {ours}",
        "places": [
            ("41 00 28 02 {buffer} 21 06 02 40 41 00 28 02 {folder}", "41 00 21 06 02 40 41 00 28 02 {folder}"),
            ("41 00 28 02 {length} 4d 0d 00", "41 00 4d 0d 00"),
            ("41 00 20 0b 36 02 {length} 41 00 20 06 36 02 {buffer}", "20 06 21 {mine}"),
            ("41 00 28 02 {buffer} 21 06 02 40 20 09", "20 {mine} 21 06 02 40 20 09"),
            ("41 00 28 02 {buffer} 22 00 0d 01", "20 {mine} 22 00 0d 01"),
        ],
        "end": "20 05 41 80 02 6a 24 00 20 00 0b",
        "uses": ("28 02 {}", "36 02 {}"),
    },
]
SIGNALS = [
    "23 00 41 a0 01 6b 22 02 24 00 41 {lock} 10 {take} 20 02 20 00 41 14 6c 22 01 41 {actions} 6a 22 03 28 02 00 22 06 36 02 9c 01",
    "23 00 41 a0 01 6b 22 01 24 00 41 {lock} 10 {take} 20 01 20 00 41 14 6c 22 02 41 {actions} 6a 22 03 28 02 00 22 04 36 02 9c 01",
]


def own_buffer(f, shape):
    """`__wasilibc_find_relpath_alloc`, with make_absolute inside: it gets one variable more, the buffer of this call."""
    groups, at = read_leb(f, 0)
    first, own = at, 0
    for _ in range(groups):
        count, at = read_leb(f, at)
        own, at = own + count, at + 1
    given, others = shape["variables"]
    if f[at - 1:at] != I32 or own != others:
        sys.exit("mend.py: the lookup of names has other variables than the one that the script knows")
    f = leb(groups + 1) + f[first:at] + b"\x01" + I32 + f[at:]
    known = {"mine": leb(given + others), **once(f, shape["start"], "the start of the lookup").groupdict()}
    known["free"] = once(f, shape["free"], "the call of free")["free"]
    known["length"] = once(f, shape["places"][1][0], "the length of the shared buffer")["length"]
    for text, new in shape["places"]:
        m = once(f, text, f"the use of the shared buffer at {text}", known)
        f = f[:m.start()] + filled(new, known) + f[m.end():]
    end = bytes.fromhex(shape["end"])
    if not f.endswith(end) or f.count(end) != 1:
        sys.exit("mend.py: the end of the lookup is another one")
    return f[:-len(end)] + filled("20 {mine} 10 {free}", known) + end, known


def ignored_signals(f, shape):
    """The function that calls the action of a signal (number: argument 0): first the actions that are no function."""
    m = once(f, shape, "the start of the action of a signal")
    actions = read_leb(m["actions"], 0)[0]
    if m["actions"] != sleb(actions):
        sys.exit("mend.py: the address of the actions is no address")
    start = b"\x20\x00\x41\x14\x6c\x28\x02" + leb(actions) + b"\x22\x01"  # the action
    start += b"\x41\x01\x46\x04\x40\x0f\x0b"  # 1, ignored by the program: return
    # 0, the default action, which for CHLD (17), URG (23) and WINCH (28) is to do nothing: return
    start += b"\x20\x01\x45\x20\x00\x41\x20\x49\x71\x04\x40\x41" + sleb(1 << 17 | 1 << 23 | 1 << 28) + b"\x20\x00\x76\x41\x01\x71\x04\x40\x0f\x0b\x0b"
    return f[:m.start()] + start + f[m.start():]


def mended(data):
    if data[:8] != b"\0asm\1\0\0\0":
        sys.exit("mend.py: this is no WebAssembly program")
    parts = list(sections(data))
    of = {kind: body for kind, body in parts if kind != 0}
    code = list(entries(of[10]))

    def the(texts, what):
        here = [(i, n) for n, text in enumerate(texts) for i, f in enumerate(code) if pattern(text).search(f)]
        if len(here) != 1:
            sys.exit(f"mend.py: {what} is there {len(here)} times and not once: this is not the program that the script knows")
        return here[0]

    lookup, n = the([shape["start"] for shape in LOOKUPS], "the lookup of names")
    signal, s = the(SIGNALS, "the action of a signal")
    code[lookup], known = own_buffer(code[lookup], LOOKUPS[n])
    code[signal] = ignored_signals(code[signal], SIGNALS[s])
    for name in ("buffer", "length"):
        for use in LOOKUPS[n]["uses"]:
            if any(filled(use.format("{" + name + "}"), known) in f for f in code):
                sys.exit(f"mend.py: the {name} that all threads share is still in use")

    # a function that says 1, and its name
    types, at = read_leb(of[1], 0)
    kinds, signature = [], None
    for i in range(types):
        first = at
        if of[1][at] != 0x60:
            sys.exit("mend.py: a type that is no function")
        for _ in range(2):
            count, at = read_leb(of[1], at + 1 if at == first else at)
            at += count
        kinds.append(of[1][first:at])
    if b"\x60\x00\x01" + I32 not in kinds:
        sys.exit("mend.py: no function of the program gives a number and takes none")
    signature = kinds.index(b"\x60\x00\x01" + I32)
    count, at = read_leb(of[3], 0)
    functions = leb(count + 1) + of[3][at:] + leb(signature)
    code.append(b"\x00\x41\x01\x0b")
    name = b"__wasix_signal_defaults_safe"
    if name in of[7]:
        sys.exit("mend.py: the program can take SIGCHLD already")
    exports, at = read_leb(of[7], 0)
    index = imported_functions(of[2]) + count
    names = leb(exports + 1) + of[7][at:] + leb(len(name)) + name + b"\x00" + leb(index)

    new = {3: functions, 7: names, 10: leb(len(code)) + b"".join(leb(len(f)) + f for f in code)}
    out = [data[:8]]
    for kind, body in parts:
        # .debug_info and its companions name places in the code, which has moved. A program does not need them to run
        if kind == 0 and body[1:8] == b".debug_":
            continue
        body = new.get(kind, body)
        out.append(bytes([kind]) + leb(len(body)) + body)
    return b"".join(out)


def imported_functions(body):
    count, at = read_leb(body, 0)
    functions = 0
    for _ in range(count):
        for _ in range(2):
            size, at = read_leb(body, at)
            at += size
        kind, at = body[at], at + 1
        if kind == 0:
            functions += 1
            at = read_leb(body, at)[1]
        elif kind in (1, 2):
            at += kind == 1
            flags, at = read_leb(body, at)
            at = read_leb(body, at)[1]
            at = read_leb(body, at)[1] if flags & 1 else at
        elif kind == 3:
            at += 2
        else:
            at = read_leb(body, at + 1)[1]
    return functions


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__.splitlines()[0])
    with open(sys.argv[1], "rb") as f:
        before = f.read()
    after = mended(before)
    with open(sys.argv[2], "wb") as f:
        f.write(after)
    print(f"mend.py: names of threads and the end of child processes, {len(before)} bytes before and {len(after)} after")
