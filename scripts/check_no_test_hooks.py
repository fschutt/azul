#!/usr/bin/env python3
"""check_no_test_hooks.py - does a binary carry the marker of a test build?

    scripts/check_no_test_hooks.py FILE...                       fail when a file holds a build marker
    scripts/check_no_test_hooks.py --expect-marker FILE...       fail when a file holds NO build marker
    scripts/check_no_test_hooks.py --expect-marker=NAME FILE...  fail when a file does not hold the marker of the feature NAME

A build of an Azlin program with a cargo feature that is for tests only puts a marker into its binary: the bytes
`AZLIN-BUILD-MARKER:<feature>:` and a sentence saying what the build is (`azlin_build_marker::weakened!`). scripts/ci/features.txt
has all of them, and scripts/ci/features_gate.py sees that none is forgotten. Three examples -
`test-hooks` (azul-appkit's `anchors::TEST_HOOKS_MARKER` and libazul's `run_mode::TEST_HOOKS_MARKER`: the update
anchor, the endpoints and the token server a drive token goes to come from files, variables and switches),
`memory-keyring` (azul-storage-azul's `azul_keyring::MEMORY_KEYRING_MARKER`: the Azlin keyring is a map of the process
and every drive key is gone at exit) and `trial` (azlin-node-setup's `server::trial::MARKER`: as root it writes system
images that a test key signed). cargo unifies features across the packages of one build, so
`cargo build --release --workspace --all-targets` can turn a dev-dependency's feature on for a binary that is meant
to ship. ANY string that starts with `AZLIN-BUILD-MARKER:` makes a file a test build, whatever the feature's name:
a feature that gets its marker tomorrow is refused with no change here. A shipped build never refers to a marker's
constant, so its binary does not hold the bytes.

`scripts/sign-release.sh release` refuses an artifact that holds one, and so do, through this file, all that packs, signs
or uploads the programs for servers and the apps: libs/azci-tools/install/release.sh (before the manifest is written and
again before it is signed), libs/azci/release-record.sh (with the release key), libs/azci-tools/upload.py,
libs/azci-tools/release_check.py and scripts/sign_apps.py.

A packed file does not show the marker of what is in it, so it is opened: tar, zip, deb, gzip, xz, bzip2 and zstd, also one inside
the other. A kind that this script knows and cannot open (a disk image, an .sdt, a Windows package, ...) is refused, because a
program in it could have any marker: ask for the program before it is packed. Two limits: a file that was packed with brotli has no
sign of it in its bytes, and neither has a kind that nobody named here. Both are read as they are.

CI builds the shipped binary and the test binary of the bridge and checks both ways (`--expect-marker` is the negative
control: a check that cannot fail checks nothing; `--expect-marker=NAME` is the one for a single feature, which a build
with another marker does not satisfy). X-DELTA-AZDRIVE-KEYS-37, X-DELTA-STRUCT3-5; tested by scripts/test_sign_release.py.
"""
import bz2
import gzip
import io
import itertools
import lzma
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile

PREFIX = b"AZLIN-BUILD-MARKER:"
# The name a marker gives its feature: between the prefix and the next colon. A marker with no readable name is a
# marker all the same (its name is empty).
NAME_MAX = 64
MARKER = re.compile(re.escape(PREFIX) + rb"([A-Za-z0-9._-]{0,%d})" % NAME_MAX)
CHUNK = 1 << 20
# A marker that starts within the last WINDOW bytes of a chunk is whole in the next read.
WINDOW = len(PREFIX) + NAME_MAX


# What the first bytes of a packed file are. The second list is of kinds that this script cannot open.
OPENED = {b"\x1f\x8b": "gzip", b"\xfd7zXZ\x00": "xz", b"BZh": "bzip2", b"\x28\xb5\x2f\xfd": "zstd", b"PK\x03\x04": "zip", b"!<arch>\n": "ar"}
CLOSED = {
    b"\x89SDT\r\n\x1a\n": "an .sdt, which is sealed",
    b"7z\xbc\xaf\x27\x1c": "a 7z archive",
    b"Rar!\x1a\x07": "a RAR archive",
    b"MSCF": "a cabinet of Windows",
    b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1": "an installer of Windows (.msi)",
    b"\xed\xab\xee\xdb": "an .rpm",
    b"xar!": "an installer of macOS (.pkg)",
    b"hsqs": "a squashfs image",
    b"\x04\x22\x4d\x18": "packed with lz4",
}
# Files in files in files: more than this is no package of ours. All that is unpacked together, so that a small file cannot fill the disk.
DEEPEST = 6
ROOM = 32 << 30


class CannotLook(OSError):
    """A packed file that this script cannot open. It is no file without a marker."""


def _kind(f):
    """`(name of the kind, whether it can be opened)`, or None for a file that is read as it is."""
    f.seek(0)
    head = f.read(600)
    f.seek(0, 2)
    size = f.tell()
    for sign, kind in OPENED.items():
        if head.startswith(sign) and (kind != "bzip2" or head[4:10] in (b"1AY&SY", b"\x17rE8P\x90")):
            return kind, True
    if head[257:262] == b"ustar":
        return "tar", True
    for sign, kind in CLOSED.items():
        if head.startswith(sign):
            return kind, False
    if head[:4] == b"\x7fELF" and head[8:10] == b"AI":
        return "an AppImage", False
    if size >= 512:
        f.seek(size - 512)
        if f.read(4) == b"koly":
            return "a disk image of macOS (.dmg)", False
    if size > 32774:
        f.seek(32769)
        if f.read(5) == b"CD001":
            return "an image of a CD (.iso)", False
    return None


class _Look:
    """One search: what was found, and how much may still be unpacked."""

    def __init__(self):
        self.names = []
        self.room = ROOM

    def spool(self, stream, where):
        """What `stream` gives, in a file of its own: a file has to be read twice, and from its end."""
        out = io.BytesIO()
        for chunk in iter(lambda: stream.read(CHUNK), b""):
            self.room -= len(chunk)
            if self.room < 0:
                raise CannotLook(f"{where} unpacks to more than {ROOM >> 30} GiB")
            if isinstance(out, io.BytesIO) and out.tell() > 32 << 20:
                small, out = out, tempfile.TemporaryFile()
                out.write(small.getbuffer())
            out.write(chunk)
        return out

    def into(self, f, where, depth=0):
        f.seek(0)
        for name in _markers_in(iter(lambda: f.read(CHUNK), b"")):
            if name not in self.names:
                self.names.append(name)
        kind = _kind(f)
        if kind is None:
            return
        kind, opens = kind
        if not opens:
            raise CannotLook(f"{where} is {kind}: this check cannot look into it. Ask for the programs in it before they are packed")
        if depth == DEEPEST:
            raise CannotLook(f"{where} is packed more than {DEEPEST} times")
        f.seek(0)
        try:
            for inside, stream in getattr(self, "of_" + kind)(f):
                name = f"{where}: {inside}" if inside else where
                with stream, self.spool(stream, name) as unpacked:
                    self.into(unpacked, name, depth + 1)
        except CannotLook:
            raise
        except Exception as error:  # each library has errors of its own for bytes that are not what they begin like
            raise CannotLook(f"{where} begins like {kind} and cannot be opened ({error})") from error

    def of_gzip(self, f):
        yield "", gzip.GzipFile(fileobj=f, mode="rb")

    def of_xz(self, f):
        yield "", lzma.LZMAFile(f)

    def of_bzip2(self, f):
        yield "", bz2.BZ2File(f)

    def of_zstd(self, f):
        try:
            from compression import zstd  # Python 3.14 and later
        except ImportError:
            pass
        else:
            yield "", zstd.ZstdFile(f)
            return
        program = shutil.which("zstd")
        if program is None:
            raise CannotLook("a file is packed with zstd, and neither this Python nor a program here can open it")
        # both files are on the disk, so neither side waits for the other
        with tempfile.TemporaryFile() as packed, tempfile.TemporaryFile() as unpacked:
            shutil.copyfileobj(f, packed, CHUNK)
            packed.seek(0)
            done = subprocess.run([program, "-dcq", "--long=31", "-M2048"], stdin=packed, stdout=unpacked, stderr=subprocess.PIPE, timeout=1800)
            if done.returncode != 0:
                raise CannotLook("zstd: " + done.stderr.decode("utf-8", "replace").strip()[:200])
            unpacked.seek(0)
            yield "", unpacked

    def of_tar(self, f):
        with tarfile.open(fileobj=f, mode="r:") as tar:
            for entry in tar:
                if entry.isreg():
                    yield entry.name, tar.extractfile(entry)

    def of_zip(self, f):
        with zipfile.ZipFile(f) as packed:
            for entry in packed.infolist():
                if not entry.is_dir():
                    yield entry.filename, packed.open(entry)

    def of_ar(self, f):
        """The members of a .deb, and those of a static library. An object file in a library was read already."""
        f.seek(0, 2)
        at, size = 8, f.tell()
        while at + 60 <= size:
            f.seek(at)
            head = f.read(60)
            if head[58:60] != b"`\n":
                raise ValueError("a member without its end")
            long = int(head[48:58])
            if long < 0 or at + 60 + long > size:
                raise ValueError("a member that goes beyond the end")
            start = f.read(min(long, 600))
            if any(start.startswith(sign) for sign in [*OPENED, *CLOSED]) or start[257:262] == b"ustar":
                f.seek(at + 60)
                yield head[:16].decode("latin-1").strip().rstrip("/"), io.BytesIO(f.read(long))
            at += 60 + long + long % 2


def build_markers(path):
    """The names of the build markers the file at `path` holds, and those of the files that are packed in it ('' for one with no readable
    name), each once, in the order they are first met. The file is read in chunks; a marker cut by a chunk's end is found, and its name is
    read whole. [`CannotLook`] for a packed file that cannot be opened."""
    look = _Look()
    with open(path, "rb") as f:
        look.into(f, str(path))
    return look.names


def markers_of(data):
    """The same for a file that is in memory."""
    look = _Look()
    look.into(io.BytesIO(data), "the file")
    return look.names


def _markers_in(chunks):
    names = []
    tail = b""
    for chunk in itertools.chain(chunks, [b""]):  # the empty one is the end
        data = tail + chunk
        for found in MARKER.finditer(data):
            if chunk and found.end() == len(data):
                break  # its name may go on in the next chunk: it is read again with it
            name = found.group(1).decode("ascii")
            if name not in names:
                names.append(name)
        tail = data[-WINDOW:]
    return names


def named(names):
    """The markers in words, for a message."""
    return "build marker%s %s" % ("s" if len(names) > 1 else "", ", ".join(n or "(no name)" for n in names))


def main(argv):
    expect = None  # None: a marker is refused; "": any marker is expected; else the name of the feature expected
    files = []
    for arg in argv:
        if arg == "--expect-marker":
            expect = ""
        elif arg.startswith("--expect-marker="):
            expect = arg[len("--expect-marker="):]
            if not expect:
                print("check_no_test_hooks: --expect-marker= wants the name of a feature", file=sys.stderr)
                return 2
        else:
            files.append(arg)
    if not files:
        print(__doc__.strip().splitlines()[0], file=sys.stderr)
        print("usage: check_no_test_hooks.py [--expect-marker[=NAME]] FILE...", file=sys.stderr)
        return 2
    bad = 0
    for path in files:
        try:
            names = build_markers(path)
        except CannotLook as e:
            print(f"check_no_test_hooks: {e}", file=sys.stderr)
            bad += 1
            continue
        except OSError as e:
            print(f"check_no_test_hooks: {path}: {e}", file=sys.stderr)
            bad += 1
            continue
        if expect is None:
            if names:
                print(f"check_no_test_hooks: {path} is a test build (it holds the {named(names)})", file=sys.stderr)
                bad += 1
            else:
                print(f"check_no_test_hooks: {path}: no marker")
        elif (expect in names) if expect else bool(names):
            print(f"check_no_test_hooks: {path}: marker present (expected): {', '.join(n or '(no name)' for n in names)}")
        else:
            what = f"{expect} marker" if expect else "build marker"
            held = f" (it holds the {named(names)})" if names else ""
            print(f"check_no_test_hooks: {path} holds no {what}{held}, and was expected to", file=sys.stderr)
            bad += 1
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
