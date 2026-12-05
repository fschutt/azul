#!/usr/bin/env python3
"""Links the cdylib again from the objects that scripts/size_analysis/linkwrap.sh kept, with more linker flags.

    python3 scripts/size_analysis/relink.py STASH OUT.so [flag ...]

Every flag is handed to the linker driver after rustc's own arguments, so a later flag wins.
Example: python3 scripts/size_analysis/relink.py link-stash out.so -Wl,--icf=all -Wl,-s
"""
import os
import re
import subprocess
import sys


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    stash, out, extra = sys.argv[1], sys.argv[2], sys.argv[3:]
    with open(os.path.join(stash, "tmpdir.txt")) as f:
        tmp = f.read().strip()
    objects = os.path.abspath(os.path.join(stash, "objects"))
    with open(os.path.join(stash, "args.bin"), "rb") as f:
        args = [a.decode() for a in f.read().split(b"\0") if a != b""]
    new = []
    skip = False
    for i, a in enumerate(args):
        if skip:
            skip = False
            continue
        if a == "-o":
            new += ["-o", os.path.abspath(out)]
            skip = True
            continue
        if a.startswith("@"):
            src = os.path.join(objects, os.path.basename(a[1:]))
            with open(src) as f:
                text = f.read()
            text = text.replace(tmp, objects)
            text = re.sub(r'"[^"]*/([^"/]*\.rcgu\.o)"', lambda m: '"' + os.path.join(objects, m.group(1)) + '"', text)
            lines = text.split("\n")
            fixed = []
            skip2 = False
            for line in lines:
                if skip2:
                    skip2 = False
                    fixed.append('"' + os.path.abspath(out) + '"')
                    continue
                if line.strip('"') == "-o":
                    skip2 = True
                fixed.append(line)
            rsp = src + ".relink"
            with open(rsp, "w") as f:
                f.write("\n".join(fixed))
            new.append("@" + rsp)
            continue
        if a.endswith(".rcgu.o"):
            new.append(os.path.join(objects, os.path.basename(a)))
            continue
        new.append(a.replace(tmp, objects))
    cmd = ["cc"] + new + extra
    p = subprocess.run(cmd, capture_output=True, text=True)
    if p.returncode != 0:
        sys.stderr.write(p.stderr[-3000:])
        sys.exit(p.returncode)
    with open(out + ".log", "w") as f:
        f.write(p.stdout[-20_000_000:])
        f.write(p.stderr[-2_000_000:])
    print(f"{out}: {os.path.getsize(out):,} bytes  flags: {' '.join(extra) or '(none)'}")


if __name__ == "__main__":
    main()
