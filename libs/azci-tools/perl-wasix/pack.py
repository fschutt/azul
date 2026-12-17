#!/usr/bin/env python3
"""pack.py --tree DIR --top NAME --out FILE [--add SOURCE=PATH ...]: the installed tree of a tool as one tar.gz archive, the same bytes on every run.

The archive holds the folder NAME with the content of DIR. Entries are sorted by path. Every entry has owner 0 and group 0, no names of owner or group,
and the time FIXED_TIME. A folder has the mode 0755, a file with any execute bit has 0755, every other file has 0644, a link has 0777.
The gzip header carries no name and the time 0.
A file of 1 MiB or more whose content equals an earlier file (in the order of the paths) is stored as a link to that file.
Left out: the manual pages, the pod documents, the folders t of tests, the files .packlist and the static libraries (.a).
--add SOURCE=PATH puts one more file at PATH inside NAME (mode 0755 when SOURCE has an execute bit or starts with "#!", else 0644).
Prints one line: the sizes of the tree before and after, the number of left-out entries and the sha256 of the archive."""
import argparse, gzip, hashlib, io, os, pathlib, stat, sys, tarfile

BIG = 1 << 20
FIXED_TIME = 499162500  # 1985-10-26 08:15:00 UTC, the time of ingest.sh for every file of a package


def left_out(rel, is_dir):
    parts = rel.split("/")
    name = parts[-1]
    if is_dir and name in ("man", "pod", "t"):
        return True
    return name == ".packlist" or name.endswith(".pod") or name.endswith(".a")


def entries(root):
    """(relative path, absolute path, is_dir) of everything that stays, sorted by path; and the number of left-out entries."""
    found, skipped = [], 0
    todo = [""]
    while todo:
        rel_dir = todo.pop()
        with os.scandir(root / rel_dir if rel_dir else root) as it:
            for e in sorted(it, key=lambda x: x.name):
                rel = f"{rel_dir}/{e.name}" if rel_dir else e.name
                is_dir = e.is_dir(follow_symlinks=False)
                if left_out(rel, is_dir):
                    skipped += 1
                    continue
                found.append((rel, e.path, is_dir))
                if is_dir:
                    todo.append(rel)
    found.sort(key=lambda x: x[0])
    return found, skipped


def tree_size(root):
    total = 0
    for base, _dirs, files in os.walk(root):
        for f in files:
            total += os.lstat(os.path.join(base, f)).st_size
    return total


def info(path, mode, kind=tarfile.REGTYPE, size=0, link=""):
    t = tarfile.TarInfo(path)
    t.type, t.mode, t.size, t.linkname = kind, mode, size, link
    t.uid = t.gid = 0
    t.uname = t.gname = ""
    t.mtime = FIXED_TIME
    return t


def pack(tree, top, out, adds=()):
    """Writes the archive and returns (entries left out, bytes of files kept, bytes of the archive, sha256 of the archive)."""
    tree = pathlib.Path(tree)
    found, skipped = entries(tree)
    members = [(top, info(top, 0o755, tarfile.DIRTYPE), None)]
    kept = 0
    big = {}  # sha256 of the content of a big file -> the path of the first file with it
    for rel, path, is_dir in found:
        name = f"{top}/{rel}"
        st = os.lstat(path)
        if is_dir:
            members.append((name, info(name, 0o755, tarfile.DIRTYPE), None))
        elif stat.S_ISLNK(st.st_mode):
            members.append((name, info(name, 0o777, tarfile.SYMTYPE, 0, os.readlink(path)), None))
        else:
            data = pathlib.Path(path).read_bytes()
            first = big.setdefault(hashlib.sha256(data).hexdigest(), name) if len(data) >= BIG else name
            if first != name:
                members.append((name, info(name, 0o777, tarfile.SYMTYPE, 0, os.path.relpath(first, os.path.dirname(name))), None))
                continue
            kept += len(data)
            members.append((name, info(name, 0o755 if st.st_mode & 0o111 else 0o644, size=len(data)), data))
    for add in adds:
        source, dest = add.split("=", 1)
        data = pathlib.Path(source).read_bytes()
        exe = bool(os.stat(source).st_mode & 0o111) or data.startswith(b"#!")
        name = f"{top}/{dest}"
        kept += len(data)
        members.append((name, info(name, 0o755 if exe else 0o644, size=len(data)), data))
    members.sort(key=lambda m: m[0])
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w", format=tarfile.PAX_FORMAT) as tar:
        for _name, tinfo, data in members:
            tar.addfile(tinfo, io.BytesIO(data) if data is not None else None)
    packed = io.BytesIO()
    with gzip.GzipFile(filename="", mode="wb", fileobj=packed, mtime=0, compresslevel=9) as gz:
        gz.write(raw.getvalue())
    pathlib.Path(out).write_bytes(packed.getvalue())
    return skipped, kept, len(packed.getvalue()), hashlib.sha256(packed.getvalue()).hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tree", required=True)
    ap.add_argument("--top", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--add", action="append", default=[])
    a = ap.parse_args()
    before = tree_size(a.tree)
    skipped, kept, size, digest = pack(a.tree, a.top, a.out, a.add)
    print(f"pack.py: files before {before / 1048576:.1f} MiB, after {kept / 1048576:.1f} MiB, {skipped} entries left out, "
          f"archive {size} bytes ({size / 1048576:.1f} MiB), sha256 {digest}")


if __name__ == "__main__":
    sys.exit(main())
