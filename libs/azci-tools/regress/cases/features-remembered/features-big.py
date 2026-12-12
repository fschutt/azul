#!/usr/bin/env python3
"""Writes a wasm module of many plain functions: its validation takes a measurable time, and the
Singlepass compiler is quick on it. features-big.py <functions> <additions per function> <out.wasm>
The exported function `go` calls the last one and returns 42."""
import sys

def u(n):
    o = bytearray()
    while True:
        b = n & 127
        n >>= 7
        o.append(b | (128 if n else 0))
        if not n:
            return bytes(o)

def vec(items):
    return u(len(items)) + b"".join(items)

def section(number, body):
    return bytes([number]) + u(len(body)) + body

def code(instructions):
    body = b"\x00" + instructions + b"\x0b"  # no locals
    return u(len(body)) + body

count, adds, out = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
# a filler: local.get 0, then (local.get 0, i32.add) `adds` times
filler = code(b"\x20\x00" + b"\x20\x00\x6a" * adds)
go = code(b"\x41\x01\x10" + u(count + 1) + b"\x1a\x41\x2a")  # call the last function with 1, drop it, return 42
last = code(b"\x20\x00")
wasm = b"\0asm\x01\0\0\0"
wasm += section(1, vec([b"\x60\x00\x01\x7f", b"\x60\x01\x7f\x01\x7f"]))
wasm += section(3, vec([b"\x00"] + [b"\x01"] * count + [b"\x01"]))
wasm += section(7, vec([u(2) + b"go" + b"\x00\x00"]))
wasm += section(10, vec([go] + [filler] * count + [last]))
open(out, "wb").write(wasm)
