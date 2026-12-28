"""release_files.py: is a file of the store one of a release that our release key signed?

A release (azci, azproxy) has a manifest of its own in the store: the rows (NAME-install, SERIAL, manifest) and (..., manifest.sig). The tools list does not
repeat its files. That a row has the name of such a program proves nothing: here the signature of the manifest of the row's own version is checked, and
the file has to be the one that the manifest names, by its size and by its SHA-256. The store names files by SHA-384, so the bytes are read once and both
sums are made of the same bytes."""
import concurrent.futures
import enum
import hashlib
import importlib.util
import pathlib
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import release_check  # noqa: E402

STORE = "https://tools.azlin.io/v1/blobs/"
PART = 1 << 20  # the most that the store gives at once
TRIES = 4
FORMATS = ("azlin-install-manifest 1", "azlin-install-manifest 2")

_spec = importlib.util.spec_from_file_location("release_rows", HERE / "install" / "release_rows.py")
rows = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rows)


class Fault(enum.Enum):
    """Why a row is no file of a signed release."""
    NO_MANIFEST = "the store has no manifest with a signature for this version"
    ALTERED = "the manifest in the store is not the one of its own row"
    NOT_SIGNED = "the release key did not sign the manifest"
    OTHER_RELEASE = "the manifest is of another program or version"
    NOT_NAMED = "the manifest names no such file"
    SIZE = "the manifest names another size"
    BYTES = "the file is not the one that the manifest names"


def reader(store):
    """read(digest, size) for the rows of an index. A file that a release has plain and the list has packed is there twice under one digest, and the store
    gives the packed one."""
    packed = {row["digest"]: int(row["stored_size"]) for row in store.values() if row.get("encoding") == "zstd"}

    def read(digest, size):
        return unpacked(from_store(digest, packed[digest])) if digest in packed else from_store(digest, size)
    return read


def unpacked(parts):
    """The parts of a zstd file, unpacked by the program zstd."""
    with tempfile.TemporaryFile() as file:
        for part in parts:
            file.write(part)
        file.seek(0)
        with subprocess.Popen(["zstd", "-q", "-d", "-c", "--long=27"], stdin=file, stdout=subprocess.PIPE) as zstd:
            while part := zstd.stdout.read(PART):
                yield part
        if zstd.returncode != 0:
            raise ValueError("the store gave a packed file that zstd cannot unpack")


def from_store(digest, size):
    """The bytes under a digest as the store keeps them, in parts, in order."""
    def part(first):
        asked = urllib.request.Request(STORE + digest.replace(":", "-"), headers={"User-Agent": "azci-tools-check/1", "Range": f"bytes={first}-{min(first + PART, size) - 1}"})
        for turn in range(1, TRIES + 1):
            try:
                with urllib.request.urlopen(asked, timeout=120) as answer:
                    return answer.read(PART + 1)
            except (OSError, urllib.error.URLError):
                if turn == TRIES:
                    raise
    with concurrent.futures.ThreadPoolExecutor(6) as pool:
        for first in range(0, size, PART * 24):  # no more than 24 MiB are held at a time
            yield from pool.map(part, range(first, min(first + PART * 24, size), PART))


def _whole(row, read):
    """The bytes of a small row, or None when they are not the ones of its digest."""
    data = b"".join(read(row["digest"], row["size"]))
    return data if "sha384:" + hashlib.sha384(data).hexdigest() == row["digest"] else None


def fault_of(row, store, read, verify, known=None):
    """The Fault of `row` ({name, version, target, digest, size}), or None when a signed manifest names exactly this file. `store`: {(name, version, target):
    row}. `read(digest, size)` gives the bytes in parts, `verify(text, signature)` raises release_check.Refused."""
    install = [store.get((f"{row['name']}-install", row["version"], part)) for part in ("manifest", "manifest.sig")]
    if None in install:
        return Fault.NO_MANIFEST
    text, signature = (_whole(one, read) for one in install)
    if text is None or signature is None:
        return Fault.ALTERED
    try:
        verify(text, signature)
    except release_check.Refused:
        return Fault.NOT_SIGNED
    lines = text.decode("ascii").splitlines()
    if lines[0] not in FORMATS or f"program {row['name']}" not in lines or f"serial {row['version']}" not in lines:
        return Fault.OTHER_RELEASE
    known = known or rows.targets()
    named = [(sha256, size) for platform, _, sha256, size, level in rows.manifest_files(text.decode("ascii")) if rows.target_of(platform, level, known) == row["target"]]
    if len(named) != 1:
        return Fault.NOT_NAMED
    if named[0][1] != row["size"]:
        return Fault.SIZE
    sums, count = (hashlib.sha256(), hashlib.sha384()), 0
    for part in read(row["digest"], row["size"]):
        count += len(part)
        for one in sums:
            one.update(part)
    return None if (sums[0].hexdigest(), "sha384:" + sums[1].hexdigest(), count) == (named[0][0], row["digest"], row["size"]) else Fault.BYTES
