#!/usr/bin/env python3
"""strace-sizes.py <trace file of strace -f -s 0 -e trace=read,pread64,write,pwrite64,lseek,readv,writev>: how big the transfers are.

Per call kind: the number of calls, the bytes, and how many returned 0, 1 to 64, 65 to 512, 513 to 4096, 4097 to 65536, more bytes.
Also: how often an lseek on a file descriptor is followed by a read or pread64 on the same descriptor (the next call on that descriptor).
Lines of a call that was interrupted by another thread and resumed later are counted for the size, not for the descriptor.
"""
import re
import sys
from collections import defaultdict

COMPLETE = re.compile(r"^\d+\s+(\w+)\((-?\d+)")
RESUMED = re.compile(r"<\.\.\. (\w+) resumed>")
RET = re.compile(r"\)\s+=\s+(-?\d+)")
BUCKETS = [(0, "0"), (64, "1-64"), (512, "65-512"), (4096, "513-4K"), (65536, "4K-64K"), (1 << 62, ">64K")]


def bucket(n):
    for hi, name in BUCKETS:
        if n <= hi:
            return name


def main():
    calls = defaultdict(lambda: [0, 0, defaultdict(int)])
    last = {}
    pairs = 0
    lines = 0
    for line in open(sys.argv[1], errors="replace"):
        lines += 1
        m = COMPLETE.match(line)
        name = fd = None
        if m:
            name, fd = m.group(1), m.group(2)
        else:
            r = RESUMED.search(line)
            if r:
                name = r.group(1)
        if name is None:
            continue
        ret = RET.search(line)
        if ret is None:
            continue
        v = int(ret.group(1))
        if name in ("read", "pread64", "write", "pwrite64", "readv", "writev"):
            c = calls[name]
            c[0] += 1
            if v >= 0:
                c[1] += v
                c[2][bucket(v)] += 1
            if fd is not None:
                if name in ("read", "pread64") and last.get(fd) == "lseek":
                    pairs += 1
                last[fd] = name
        elif name == "lseek":
            c = calls[name]
            c[0] += 1
            if fd is not None:
                last[fd] = "lseek"
    out = []
    for name in sorted(calls, key=lambda k: -calls[k][0]):
        n, b, hist = calls[name]
        h = " ".join("%s:%d" % (nm, hist[nm]) for _, nm in BUCKETS if hist.get(nm))
        out.append("%s %d calls%s%s" % (name, n, (", %d bytes" % b) if name != "lseek" else "", (" [" + h + "]") if h else ""))
    out.append("lseek followed by a read of the same descriptor: %d" % pairs)
    print(" | ".join(out) if out else "no matching lines in %d lines" % lines)


main()
