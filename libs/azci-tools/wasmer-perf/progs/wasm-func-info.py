#!/usr/bin/env python3
# wasm-func-info.py <module.wasm> <function index>...
# For each function index of the module (the index space counts the imported functions first): the size of the body, the number of locals, the number of
# instructions, the instruction kinds that tell what a function is (loops, calls, indirect calls, loads, stores, memory.copy, memory.fill, atomics) and the
# first called functions. A module without a name section gives no names, so this is the only way to say what a hot function looks like.
# The decoder knows the MVP, sign extension, saturating conversions, bulk memory and the atomics prefix. It stops at SIMD or a prefix it does not know and says so.
import sys


def leb(d, i):
    n = 0
    sh = 0
    while True:
        b = d[i]
        i += 1
        n |= (b & 0x7F) << sh
        sh += 7
        if not b & 0x80:
            return n, i


def sleb(d, i):
    n = 0
    sh = 0
    while True:
        b = d[i]
        i += 1
        n |= (b & 0x7F) << sh
        sh += 7
        if not b & 0x80:
            if b & 0x40:
                n -= 1 << sh
            return n, i


def sections(d):
    i = 8
    out = {}
    while i < len(d):
        sid = d[i]
        i += 1
        n, i = leb(d, i)
        if sid != 0:
            out[sid] = (i, i + n)
        i += n
    return out


BLOCKS = {0x02, 0x03, 0x04}
NAMES = {0x03: "loop", 0x10: "call", 0x11: "call_indirect", 0x0E: "br_table"}


def decode(d, i, end):
    kinds = {}
    calls = []
    count = 0

    def bump(k):
        kinds[k] = kinds.get(k, 0) + 1

    while i < end:
        op = d[i]
        i += 1
        count += 1
        if op in (0x02, 0x03, 0x04):
            t = d[i]
            if t == 0x40 or 0x6F <= t <= 0x7F:
                i += 1
            else:
                _, i = sleb(d, i)
            if op == 0x03:
                bump("loop")
        elif op in (0x0C, 0x0D, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0xD2):
            _, i = leb(d, i)
        elif op == 0x0E:
            n, i = leb(d, i)
            for _ in range(n + 1):
                _, i = leb(d, i)
            bump("br_table")
        elif op == 0x10:
            t, i = leb(d, i)
            calls.append(t)
            bump("call")
        elif op == 0x11:
            _, i = leb(d, i)
            _, i = leb(d, i)
            bump("call_indirect")
        elif 0x28 <= op <= 0x3E:
            _, i = leb(d, i)
            _, i = leb(d, i)
            bump("load" if op <= 0x35 else "store")
        elif op in (0x3F, 0x40):
            i += 1
        elif op == 0x41 or op == 0x42:
            _, i = sleb(d, i)
        elif op == 0x43:
            i += 4
        elif op == 0x44:
            i += 8
        elif op in (0xD0,):
            i += 1
        elif op == 0xFC:
            sub, i = leb(d, i)
            if sub <= 7:
                pass
            elif sub == 8:
                _, i = leb(d, i)
                i += 1
            elif sub == 9:
                _, i = leb(d, i)
            elif sub == 10:
                i += 2
                bump("memory.copy")
            elif sub == 11:
                i += 1
                bump("memory.fill")
            elif sub in (12, 14):
                _, i = leb(d, i)
                _, i = leb(d, i)
            elif sub in (13, 15, 16, 17):
                _, i = leb(d, i)
            else:
                kinds["stopped at prefix 0xFC %d" % sub] = 1
                break
        elif op == 0xFE:
            sub, i = leb(d, i)
            if sub == 3:
                pass
            else:
                _, i = leb(d, i)
                _, i = leb(d, i)
                bump("atomic")
        elif op == 0xFD:
            kinds["stopped at SIMD"] = 1
            break
        # every other opcode has no immediate
    return count, kinds, calls


def main():
    d = open(sys.argv[1], "rb").read()
    want = [int(x) for x in sys.argv[2:]]
    s = sections(d)
    n_imp = 0
    if 2 in s:
        i, e = s[2]
        n, i = leb(d, i)
        for _ in range(n):
            for _ in range(2):
                k, i = leb(d, i)
                i += k
            kind = d[i]
            i += 1
            if kind == 0:
                n_imp += 1
                _, i = leb(d, i)
            elif kind == 1:
                i += 1
                f = d[i]
                i += 1
                _, i = leb(d, i)
                if f & 1:
                    _, i = leb(d, i)
            elif kind == 2:
                f = d[i]
                i += 1
                _, i = leb(d, i)
                if f & 1:
                    _, i = leb(d, i)
            elif kind == 3:
                i += 2
    i, e = s[10]
    n, i = leb(d, i)
    bodies = []
    for _ in range(n):
        sz, i = leb(d, i)
        bodies.append((i, i + sz))
        i += sz
    print("module %s: %d imported functions, %d defined, code section %d bytes" % (sys.argv[1].rsplit("/", 1)[-1], n_imp, n, e - s[10][0]))
    for idx in want:
        k = idx - n_imp
        if not 0 <= k < n:
            print("function %d: outside the module" % idx)
            continue
        b, be = bodies[k]
        ng, j = leb(d, b)
        locs = 0
        for _ in range(ng):
            c, j = leb(d, j)
            locs += c
            j += 1
        cnt, kinds, calls = decode(d, j, be)
        print("function %d: body %d bytes, %d locals, %d instructions, %s, first calls %s" % (
            idx, be - b, locs, cnt, ", ".join("%s %d" % kv for kv in sorted(kinds.items(), key=lambda x: -x[1])) or "no loads or calls", calls[:6]))


main()
