#!/usr/bin/env python3
"""A network for the what-if table: the account variant of a replay, with the Linux runners of GitHub
replaced by N machines of your own. macOS and Windows jobs stay on GitHub (own machines here are
Linux), with the same limits and the same other jobs of the account.

    python3 -I whatif_network.py <account.toml> <machines> <out.toml> [cores] [link_mbps] [speed in thousandths: 1000 is the speed of a GitHub runner] [lockdown: the word, or nothing] [mac<N>: N own macOS machines]

With `lockdown` the own machines run native steps in the lockdown, which the native lane of `plan --lanes` needs.
With `mac2` two own macOS machines (arm64, 8 cores, 32 GB, the speed of a hosted macOS runner) take macOS jobs before the hosted ones.
"""
import re
import sys


def main(argv):
    source, machines, out = argv[1], int(argv[2]), argv[3]
    cores = int(argv[4]) if len(argv) > 4 else 8
    link = int(argv[5]) if len(argv) > 5 else 1000
    speed = int(argv[6]) if len(argv) > 6 else 1000
    lockdown = len(argv) > 7 and argv[7] == "lockdown"
    macs = int(argv[8][3:]) if len(argv) > 8 and argv[8].startswith("mac") else 0
    text = open(source).read()
    parts = re.split(r"(?m)^(?=\[)", text)
    kept = [p for p in parts if 'name = "gh-linux"' not in p]
    own = (
        "[[node]]\n"
        'name = "own"\n'
        f"count = {machines}\n"
        'os = "linux"\n'
        'arch = "x64"\n'
        f"cores = {cores}\n"
        f"memory_gb = {cores * 4}\n"
        'tier = "own"\n'
        "native = true\n"
        + ("lockdown = true\n" if lockdown else "")
        + f"link_mbps = {link}\n"
        + f"speed = {speed}\n"
        + "same_os = true\n\n"
    )
    if macs:
        own += (
            "[[node]]\n"
            'name = "own-mac"\n'
            f"count = {macs}\n"
            'os = "macos"\n'
            'arch = "arm64"\n'
            "cores = 8\n"
            "memory_gb = 32\n"
            'tier = "own"\n'
            "native = true\n"
            + ("lockdown = true\n" if lockdown else "")
            + f"link_mbps = {link}\n"
            + f"speed = {speed}\n"
            + "same_os = true\n\n"
        )
    # nodes first, then the pools and the other jobs
    nodes = [p for p in kept if p.startswith("[[node]]")]
    rest = [p for p in kept if not p.startswith("[[node]]")]
    header = rest[0] if rest and not rest[0].startswith("[") else ""
    rest = rest[1:] if header else rest
    with open(out, "w") as f:
        f.write(f"# {machines} own Linux machines of {cores} cores instead of the Linux runners of GitHub. Made by whatif_network.py.\n")
        f.write(header)
        f.write("".join(nodes))
        f.write(own)
        f.write("".join(rest))


main(sys.argv)
