#!/usr/bin/env python3
"""tool_for_tests.py NAME --into FOLDER: loads a program that a test needs, and prints the folder to put before PATH.

    PATH="$(python3 -I scripts/ci/tool_for_tests.py zig --into "$RUNNER_TEMP/tools"):$PATH" cargo test -p azul-doc zig

It loads only what stands in tools_for_tests.txt for this system, and compares the SHA-256 before it unpacks or starts anything. A copy that lies in FOLDER
already is compared in the same way. It ends with 1 and unpacks nothing when a file has another sum, and with 2 when the list has no such program for
this system: the test then says itself what is missing."""
import argparse, hashlib, pathlib, platform, shutil, sys, tarfile, tempfile, urllib.request

LIST = pathlib.Path(__file__).with_name("tools_for_tests.txt")
FIELDS = ("name", "version", "system", "address", "sha256", "folder", "test")


def rows(path):
    lines = [l for l in path.read_text().splitlines() if l.strip() and not l.startswith("#")]
    return [dict(zip(FIELDS, (f.strip() for f in l.split("|")), strict=True)) for l in lines]


def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def load(row, into):
    """The folder of the program, unpacked from an archive whose sum was compared in this run."""
    into.mkdir(parents=True, exist_ok=True)
    archive = into / row["address"].rsplit("/", 1)[1]
    if not archive.exists() or digest(archive) != row["sha256"]:
        with urllib.request.urlopen(row["address"], timeout=300) as answer, open(archive, "wb") as f:
            shutil.copyfileobj(answer, f)
    if (got := digest(archive)) != row["sha256"]:
        archive.unlink()
        sys.exit(f"tool_for_tests.py: {row['address']} has the sha256 {got}, and tools_for_tests.txt names {row['sha256']}. Nothing was unpacked")
    # always unpacked anew: nobody compares the files of a folder that lies there from an earlier run
    fresh = pathlib.Path(tempfile.mkdtemp(prefix=f"{row['name']}-{row['version']}-", dir=into))
    with tarfile.open(archive) as tar:
        tar.extractall(fresh, filter="data")
    return fresh / row["folder"]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("name")
    ap.add_argument("--into", type=pathlib.Path, required=True)
    ap.add_argument("--list", type=pathlib.Path, default=LIST)
    a = ap.parse_args()
    system = f"{platform.machine()}-{platform.system().lower()}"
    row = next((r for r in rows(a.list) if (r["name"], r["system"]) == (a.name, system)), None)
    if row is None:
        print(f"tool_for_tests.py: tools_for_tests.txt has no {a.name} for {system}", file=sys.stderr)
        sys.exit(2)
    print(load(row, a.into.resolve()))


if __name__ == "__main__":
    main()
