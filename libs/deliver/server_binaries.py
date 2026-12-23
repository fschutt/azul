#!/usr/bin/env python3
"""server_binaries.py: writes server-binaries.json, the list of the server programs that AzWorkspace pins, from what was built.

    server_binaries.py publish DIR SECOND_BUILT_TXT    the list of a release: two hosts built the same bytes
    server_binaries.py local DIR                       the list for a test on one computer: `local_path`, no address, not published

DIR is the folder that build-server-binaries.sh made: azdrive for both processors and built.txt. SECOND_BUILT_TXT is the built.txt of another
host. Both must name the same commit, version, files, SHA-256 and sizes, and the files in DIR must be those. DIR/server-binaries.json is then the
list; its addresses are those of the GitHub prerelease `server-tools-<version>`. Nothing is uploaded here. The exit code is 0 only when the list was
written."""

import hashlib
import json
import pathlib
import re
import sys

NAME = "azdrive"
TARGETS = ("x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl")
RELEASES = "https://github.com/fschutt/azul/releases/download"


class Refused(Exception):
    """Why there is no list."""


def built(path):
    """What a built.txt says: (commit, version, {file: (sha256, size)})."""
    text = pathlib.Path(path).read_text(encoding="utf-8")

    def one(pattern, what):
        found = re.findall(pattern, text, re.M)
        if len(found) != 1:
            raise Refused(f"{path} names {len(found)} times {what}")
        return found[0]

    commit = one(r"^commit ([0-9a-f]{40})$", "a commit")
    version = one(r"^version (\d+\.\d+\.\d+)$", "a version")
    lines = re.findall(r"^file (\S+) ([0-9a-f]{64}) (\d+)$", text, re.M)
    files = {name: (digest, int(size)) for name, digest, size in lines}
    if sorted(files) != sorted(f"{NAME}-{target}" for target in TARGETS) or len(lines) != len(files):
        raise Refused(f"{path} has other files than {NAME} for the two processors: {sorted(name for name, _, _ in lines)}")
    return commit, version, files


def entries(folder, version, files, published):
    out = []
    for target in TARGETS:
        name = f"{NAME}-{target}"
        data = (folder / name).read_bytes()
        if (hashlib.sha256(data).hexdigest(), len(data)) != files[name]:
            raise Refused(f"{folder / name} is not the file that built.txt names")
        entry = {"name": NAME, "version": version, "target": target, "url": f"{RELEASES}/server-tools-{version}/{name}" if published else ""}
        entry |= {"sha256": files[name][0], "size": files[name][1]}
        if not published:
            entry["local_path"] = name
        out.append(entry)
    return out


def make(folder, second):
    """The list of what is in `folder`; `second` is the built.txt of another host, None for a local list."""
    first = built(folder / "built.txt")
    if second is not None:
        if pathlib.Path(second).resolve() == (folder / "built.txt").resolve():
            raise Refused("the second built.txt is the first one: a release is built on two hosts")
        other = built(second)
        for what, here, there in zip(("commit", "version", "files"), first, other):
            if here != there:
                raise Refused(f"the two hosts differ in the {what}: {here} and {there}")
    commit, version, files = first
    published = second is not None
    return {"version": 1, "published": published, "commit": commit, "binaries": entries(folder, version, files, published)}


def main(args):
    if not ((len(args) == 3 and args[0] == "publish") or (len(args) == 2 and args[0] == "local")):
        print(__doc__, file=sys.stderr)
        return 2
    folder = pathlib.Path(args[1])
    try:
        text = json.dumps(make(folder, args[2] if args[0] == "publish" else None), indent=2) + "\n"
    except (Refused, OSError, UnicodeDecodeError) as why:
        print(f"server_binaries.py: {why}", file=sys.stderr)
        return 1
    (folder / "server-binaries.json").write_text(text, encoding="utf-8")
    print(text, end="")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
