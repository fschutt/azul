#!/usr/bin/env python3
"""perf-fold.py <perf script text> <out folded file> [top]

Input: `perf script -F comm,tid,ip,sym,dso` of a recording with call graphs (blocks separated by an empty line, the first line of a block is the thread,
then one line per frame, the leaf first). Output: a folded-stack file (root;...;leaf count, the format of flame graph tools), and on stdout the top stacks and the
top leaf frames. Only text: no picture is made."""
import collections
import re
import sys


def main():
    folded = collections.Counter()
    leaf = collections.Counter()
    total = 0
    block = []

    def flush():
        nonlocal total
        if len(block) < 2:
            return
        frames = []
        for l in block[1:]:
            m = re.match(r"\s*[0-9a-f]+\s+(.*?)\s+\(([^)]*)\)\s*$", l)
            if m:
                name = re.sub(r"\+0x[0-9a-f]+$", "", m.group(1))
                if name == "[unknown]":
                    name = "[unknown:%s]" % m.group(2).split("/")[-1][:20]
                frames.append(name[:90])
        if not frames:
            return
        total += 1
        leaf[frames[0]] += 1
        folded[";".join(reversed(frames[:40]))] += 1

    for line in open(sys.argv[1], errors="replace"):
        if not line.strip():
            flush()
            block = []
        else:
            block.append(line.rstrip("\n"))
    flush()
    top = int(sys.argv[3]) if len(sys.argv) > 3 else 30
    with open(sys.argv[2], "w") as f:
        for k, v in folded.most_common(2000):
            f.write("%s %d\n" % (k, v))
    print("samples with a stack: %d, distinct stacks: %d" % (total, len(folded)))
    print("--- top %d leaf frames (self)" % top)
    for k, v in leaf.most_common(top):
        print("  %6.2f%%  %s" % (100.0 * v / max(total, 1), k))
    print("--- top %d folded stacks (root;...;leaf, the last 6 frames shown)" % top)
    for k, v in folded.most_common(top):
        parts = k.split(";")
        print("  %6.2f%%  %s%s" % (100.0 * v / max(total, 1), "..;" if len(parts) > 6 else "", ";".join(parts[-6:])))


if __name__ == "__main__":
    main()
