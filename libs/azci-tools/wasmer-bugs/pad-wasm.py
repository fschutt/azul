#!/usr/bin/env python3
"""pad-wasm.py <module.wasm> <MB>: appends a custom section of <MB> MiB to the module, in place. The module runs as before; it is only larger, so that
reading and hashing the file costs something (exec-cache.c, the case exec-cache)."""
import pathlib, sys


def leb(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


path = pathlib.Path(sys.argv[1])
payload = bytes((i * 7) & 0xFF for i in range(4096)) * (int(sys.argv[2]) * 1024 * 1024 // 4096)
body = leb(3) + b"pad" + payload
path.write_bytes(path.read_bytes() + b"\x00" + leb(len(body)) + body)
