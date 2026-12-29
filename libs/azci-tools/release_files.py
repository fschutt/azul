"""release_files.py: checks that a file in the tool store belongs to a release signed with our release key.

Each release of a program such as azci or azproxy puts a signed manifest into the store, next to the program files. Example for azproxy with serial 2026122401:

    azproxy          2026122401  server-x86_64-unknown-linux-musl   the program
    azproxy-install  2026122401  manifest                           a text with the SHA-256 and the size of every file of the release
    azproxy-install  2026122401  manifest.sig                       the signature of that text

The rows of our own build of the mail server have the name stalwart. Their signed text is the list of the mail server (stalwart/make-list.sh), which has lines
of its own.

fault_of() takes the row of a program file, checks the signature of the manifest with the same serial, downloads the file and compares its size and SHA-256
with the line in the manifest. The store names files by SHA-384, so both sums are computed during the one download."""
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
PART = 1 << 20  # the store answers a request with at most 1 MiB
TRIES = 4
MAIL_SERVER = "azlin-mail-server 1"  # the first line of the list of the mail server
FORMATS = ("azlin-install-manifest 1", "azlin-install-manifest 2", MAIL_SERVER)

_spec = importlib.util.spec_from_file_location("release_rows", HERE / "install" / "release_rows.py")
rows = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(rows)


class Fault(enum.Enum):
    """The reason why a file fails the check, as the check prints it."""
    NO_MANIFEST = "the store has no manifest with a signature for this version"
    ALTERED = "the manifest in the store is not the one of its own row"
    NOT_SIGNED = "the release key did not sign the manifest"
    OTHER_RELEASE = "the manifest is of another program or version"
    NOT_NAMED = "the manifest names no such file"
    SIZE = "the manifest names another size"
    BYTES = "the file is not the one that the manifest names"


def reader(store):
    """Returns read(digest, size), which downloads a file and yields its bytes in parts.

    The store can hold one file twice under the same digest, plain and packed with zstd, and then sends the packed copy. Example: PHP for azproxy is plain in
    the release and packed in the tools list. read() unpacks such a file, so the caller always gets the plain bytes."""
    packed = {row["digest"]: int(row["stored_size"]) for row in store.values() if row.get("encoding") == "zstd"}

    def read(digest, size):
        return unpacked(from_store(digest, min(packed[digest], size + PART)), size) if digest in packed else from_store(digest, size)
    return read


def unpacked(parts, size):
    """Unpacks a zstd file with the program zstd and yields the plain bytes in parts.

    `size` is the size that the plain file should have. Unpacking ends with the first part that goes beyond it: a packed file of 1 MB that would grow to
    100 GB is stopped after about `size` bytes, and the caller sees from the count that the file is too long."""
    count = 0
    with tempfile.TemporaryFile() as file:
        for part in parts:
            file.write(part)
        file.seek(0)
        with subprocess.Popen(["zstd", "-q", "-d", "-c", "--long=27"], stdin=file, stdout=subprocess.PIPE) as zstd:
            while part := zstd.stdout.read(PART):
                yield part
                count += len(part)
                if count > size:
                    zstd.kill()
                    return
        if zstd.returncode != 0:
            raise ValueError("the store gave a packed file that zstd cannot unpack")


def from_store(digest, size):
    """Downloads the first `size` bytes stored under `digest`, six parts at a time, and yields them in order."""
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
        for first in range(0, size, PART * 24):  # keeps at most 24 MiB in memory
            yield from pool.map(part, range(first, min(first + PART * 24, size), PART))


def _whole(row, read):
    """Downloads a small file, for example a manifest. Returns None when its SHA-384 differs from the digest of the row."""
    data = b"".join(read(row["digest"], row["size"]))
    return data if "sha384:" + hashlib.sha384(data).hexdigest() == row["digest"] else None


def named_files(text, program, known):
    """Returns (target, sha256, size) for each file of `program` that a signed text says is in our store.

    A manifest names our files only. The list of the mail server names the downloads of the Stalwart project too, so a line counts when it has an address in
    our store, and the address says which row it is:

        file server x86_64-unknown-linux-musl <sha256> <size> https://tools.azlin.io/install/stalwart/stalwart-server-x86_64-linux
        source <sha256> <size> https://tools.azlin.io/install/stalwart/stalwart-source"""
    if text.splitlines()[0] != MAIL_SERVER:
        return [(rows.target_of(platform, level, known), sha256, size) for platform, _, sha256, size, level in rows.manifest_files(text)]
    ours, files = f"{rows.ADDRESS}/{program}/{program}-", []
    for line in text.splitlines():
        words = line.split(" ")
        if words[0] not in ("file", "source"):
            continue
        words = words[3:] if words[0] == "file" else words[1:]
        if len(words) < 3 or not words[1].isdigit():
            raise rows.Wrong(f"the list of the mail server has a line that cannot be read: {line}")
        files += [(rows.target_of(address.removeprefix(ours), "", known), words[0], int(words[1])) for address in words[2:] if address.startswith(ours)]
    return files


def fault_of(row, store, read, verify, known=None):
    """Checks one file. Returns None when a signed manifest names exactly this file, otherwise the Fault.

    row: {"name": "azproxy", "version": "2026122401", "target": "server-x86_64-unknown-linux-musl", "digest": "sha384:...", "size": 1234}
    store: all rows of the store by (name, version, target)
    read(digest, size): yields the bytes of a file in parts, see reader()
    verify(text, signature): raises release_check.Refused for a wrong signature"""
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
    named = [(sha256, size) for target, sha256, size in named_files(text.decode("ascii"), row["name"], known) if target == row["target"]]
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
