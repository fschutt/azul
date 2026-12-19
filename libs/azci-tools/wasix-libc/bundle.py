#!/usr/bin/env python3
"""bundle.py <folder> <out.tar> <name> ...: the sysroot archives <folder>/<name>.tar.gz as one tar, in the order given, under wasix-sysroot-azlin1/.
The store keeps a tool as one file, so the five sysroots of the azlin1 line are one file. The tar is plain (the members are gzip files already) and the
same bytes on every machine: USTAR headers, mode 0644, owner 0, time 0, no folder entries."""
import pathlib, sys, tarfile

folder, out, names = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3:]
if not names:
    sys.exit("bundle.py: name at least one sysroot")
with open(out, "wb") as raw, tarfile.open(fileobj=raw, mode="w", format=tarfile.USTAR_FORMAT) as tar:
    for name in names:
        path = folder / f"{name}.tar.gz"
        info = tarfile.TarInfo(f"wasix-sysroot-azlin1/{name}.tar.gz")
        info.size, info.mode, info.mtime = path.stat().st_size, 0o644, 0
        info.uid = info.gid = 0
        info.uname = info.gname = ""
        with open(path, "rb") as data:
            tar.addfile(info, data)
