#!/usr/bin/env python3
"""Writes a wasm module whose exported function `go` calls a function that lies behind
<fillers> large functions. farcall.py <fillers> <out.wasm>"""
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

fillers, out = int(sys.argv[1]), sys.argv[2]
# a filler: local.get 0, then (f32.convert_i32_s, i32.trunc_f32_s) 2000 times. Each pair is two
# bytes of wasm and a long run of machine code, because the truncation checks its range.
filler = code(b"\x20\x00" + b"\xb2\xa8" * 2000)
go = code(b"\x10" + u(fillers + 1))  # call the last function
far = code(b"\x41\x2a")  # i32.const 42
wasm = b"\0asm\x01\0\0\0"
wasm += section(1, vec([b"\x60\x00\x01\x7f", b"\x60\x01\x7f\x01\x7f"]))
wasm += section(3, vec([b"\x00"] + [b"\x01"] * fillers + [b"\x00"]))
wasm += section(7, vec([u(2) + b"go" + b"\x00\x00"]))
wasm += section(10, vec([go] + [filler] * fillers + [far]))
open(out, "wb").write(wasm)
