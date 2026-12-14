#!/usr/bin/env python3
"""A network for the what-if of the floor of the plan: the account network without the hosted macOS runners (nomac_network.py, and
whatif_network.py for the own Linux machines), changed in one or two ways.

    python3 -I floor_network.py <in.toml> <out.toml> [nobusy] [win<N>]

nobusy  the spans in which other runs of the account hold slots are left out: the jobs of the plan find the pool of GitHub free.
win<N>  N own Windows machines (8 cores, 32 GB, the speed of a hosted core) are added: a Windows job takes one before a hosted runner.
"""
import re
import sys


def main(argv):
    text = open(argv[1]).read()
    flags = argv[3:]
    parts = re.split(r"(?m)^(?=\[)", text)
    kept = [p for p in parts if not ("nobusy" in flags and p.startswith("[busy]"))]
    windows = [int(f[3:]) for f in flags if f.startswith("win") and f[3:].isdigit()]
    if windows:
        node = (
            "[[node]]\n"
            'name = "own-win"\n'
            f"count = {windows[0]}\n"
            'os = "windows"\n'
            'arch = "x64"\n'
            "cores = 8\n"
            "memory_gb = 32\n"
            'tier = "own"\n'
            "native = true\n"
            "lockdown = true\n"
            "link_mbps = 1000\n"
            "speed = 1000\n"
            "same_os = true\n\n"
        )
        at = max(i for i, p in enumerate(kept) if p.startswith("[[node]]"))
        kept.insert(at + 1, node)
    with open(argv[2], "w") as out:
        out.write("# What-if of the floor. Made by floor_network.py.\n")
        out.write("".join(kept))


main(sys.argv)
