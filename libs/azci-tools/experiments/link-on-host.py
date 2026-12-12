#!/usr/bin/env python3
"""Runs, on the host, the linker command that a rustc inside Wasmer printed.

link-on-host.py <compiler output> <guest dir>=<host dir>...
The compiler ran with --verbose --print link-args -C save-temps."""
import os
import re
import shlex
import subprocess
import sys

log, maps = sys.argv[1], dict(a.split("=", 1) for a in sys.argv[2:])
line = next((l for l in open(log, errors="replace") if '"-o"' in l), None)
if line is None:
    sys.exit("no linker command in the compiler's output")
words = shlex.split(line)
LINKERS = ("cc", "clang", "gcc")
start = next((i for i, w in enumerate(words) if os.path.basename(w) in LINKERS), None)
if start is None:
    sys.exit("not a command for cc or clang: " + line[:300])

# A guest path stands alone or follows "=" or ",".
guest = re.compile(r"(^|[=,])(%s)(?=/|,|$)" % "|".join(map(re.escape, maps)))
args = [guest.sub(lambda m: m.group(1) + maps[m.group(2)], w) for w in words[start + 1 :]]
cmd = [os.path.basename(words[start])] + args

# oligamiq's rustc puts its temporary folder in the guest's "/", which only exists in memory,
# so its symbols.o is lost. That file only names symbols the linker must keep: an empty
# object stands in for it.
for i, a in enumerate(cmd):
    if os.path.basename(a) == "symbols.o" and not os.path.exists(a):
        stand_in = os.path.abspath(log) + ".symbols.o"
        subprocess.check_call([cmd[0], "-arch", "arm64", "-c", "-x", "c", os.devnull, "-o", stand_in])
        print("symbols.o is not on disk, using an empty object:", a)
        cmd[i] = stand_in

print("host linker:", len(cmd), "arguments:", " ".join(cmd)[:600], "...")
sys.exit(subprocess.call(cmd))
