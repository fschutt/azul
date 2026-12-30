#!/usr/bin/env python3
"""release_rows.py: what a release of the install source has to hold, its rows for the store, and whether a visitor gets it. release.sh calls it.

  release_rows.py whole PROGRAM PLATFORM[@LEVEL]=FILE...            is every file there, for both processors, made for the one it names, and no test build
  release_rows.py risen NAME VERSION PLATFORM=FILE...               has a program that servers replace by its version a new version, when its bytes are new;
                                                                    prints the lines that its release adds to released-programs.txt
  release_rows.py rows OUT_DIR PROGRAM VERSION SERIAL COMMIT        OUT_DIR/rows.json, one row for each file of the manifest, and to-sign.txt
  release_rows.py fetched OUT_DIR PROGRAM [ADDRESS]                 downloads the manifest and every file of it as a visitor does, and compares

Exit code: 0 good, 1 a fault (each one is named), 2 wrong use.
"""
import enum
import hashlib
import http.client
import json
import pathlib
import re
import struct
import sys
import time
import urllib.error
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parents[2] / "scripts"))
import check_no_test_hooks  # noqa: E402

NAMES = HERE.parent / "worker" / "install-names.mjs"
ADDRESS = "https://tools.azlin.io/install"
# ARM servers count as much as x86-64: a program for one of them is released for both.
PROCESSORS = {"x86_64": 62, "aarch64": 183}  # e_machine of an ELF file
SERVER_PARTS = ("server", "runner", "root", "engine")
NEEDED = {
    "azci": [f"{cpu}-linux" for cpu in PROCESSORS],
    "azproxy": [f"{part}-{cpu}-linux" for part in SERVER_PARTS for cpu in PROCESSORS] + ["package-php", "package-php-browser", "licences"],
}
TRIES = 3
# Every release of the programs that a server replaces by their version alone, one line for each file: NAME VERSION PLATFORM SHA-384.
RELEASED = HERE / "released-programs.txt"
# These files of a release are such a program: the part of the platform, and the name of the program.
BY_VERSION = {"azproxy": {"root": "azlin-root"}}


class Wrong(Exception):
    """The release is not whole. The text names what."""


class Got(enum.Enum):
    """How the download of one file ended."""
    SAME = "the same bytes"
    OTHER = "other bytes"
    SHORT = "cut off"
    LONG = "too long"
    REFUSED = "refused"
    NO_ANSWER = "no answer"


def targets(text=None):
    """The target of each platform, from the table of the download Worker: a name that it does not know cannot be downloaded."""
    text = NAMES.read_text() if text is None else text
    table = re.search(r"^const TARGETS = \{\n(.*?)^\};$", text, re.S | re.M)
    if not table:
        raise Wrong(f"{NAMES} has no table TARGETS")
    found = {}
    for line in table[1].splitlines():
        if not line.strip() or line.strip().startswith("//"):
            continue
        entry = re.fullmatch(r'\s*"([^"]+)": "([^"]+)",', line)
        if not entry:
            raise Wrong(f"{NAMES}: this line of TARGETS cannot be read: {line.strip()}")
        found[entry[1]] = entry[2]
    return found


def target_of(platform, level, known):
    if platform not in known:
        raise Wrong(f"{platform}: the download Worker has no such platform (worker/install-names.mjs), so nobody could download it")
    return known[platform] + (f"-{level}" if level else "")


def other_processor(platform):
    """The same file for the other processor, or None when the platform is not one of Linux on a processor."""
    words = re.fullmatch(r"((?:[a-z]+-)?)(x86_64|aarch64)-linux", platform)
    return f"{words[1]}{'aarch64' if words[2] == 'x86_64' else 'x86_64'}-linux" if words else None


def missing(program, platforms):
    """What a release of `program` lacks, by name."""
    there = set(platforms)
    pairs = {other for platform in there if (other := other_processor(platform))}
    return sorted((set(NEEDED.get(program, [])) | pairs) - there)


def processor_fault(platform, head):
    """What is wrong with the first bytes of a file for Linux, or None."""
    words = re.fullmatch(r"(?:[a-z]+-)?(x86_64|aarch64)-linux", platform)
    if not words:
        return None
    if len(head) < 20 or head[:4] != b"\x7fELF":
        return "is no program for Linux"
    machine = struct.unpack("<H", head[18:20])[0]
    if machine != PROCESSORS[words[1]]:
        named = {number: name for name, number in PROCESSORS.items()}.get(machine, f"processor {machine}")
        return f"is a program for {named}"
    return None


def test_build_fault(file):
    """What is wrong with a build for tests or for a trial, or None. Such a program trusts test keys, for example, and carries a mark in its bytes."""
    marks = check_no_test_hooks.build_markers(file)
    return f"is a test build ({check_no_test_hooks.named(marks)})" if marks else None


def whole(program, entries):
    known, platforms, faults = targets(), [], []
    for entry in entries:
        spec, equals, file = entry.partition("=")
        if not equals:
            raise Wrong(f"'{entry}' is not PLATFORM[@LEVEL]=FILE")
        platform, _, level = spec.partition("@")
        target_of(platform, level, known)
        platforms.append(platform)
        try:
            with open(file, "rb") as opened:
                fault = processor_fault(platform, opened.read(20)) or test_build_fault(file)
        except OSError as error:
            fault = f"cannot be read ({error.strerror})"
        if fault:
            faults.append(f"{platform}: {file} {fault}")
    faults += [f"{platform}: missing" for platform in missing(program, platforms)]
    if faults:
        raise Wrong(f"the release of {program} is not whole:\n  " + "\n  ".join(faults))
    print(f"{program}: {len(platforms)} files, for both processors")


def number(version):
    """The three numbers of a version, to compare it with another one."""
    if not re.fullmatch(r"(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}", version):
        raise Wrong(f"'{version}' is not a version of three numbers")
    return tuple(map(int, version.split(".")))


def released():
    """The lines of RELEASED: (name, version, platform, SHA-384)."""
    lines = []
    for line in RELEASED.read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        words = tuple(line.split(" "))
        if len(words) != 4 or not re.fullmatch(r"[0-9a-f]{96}", words[3]):
            raise Wrong(f"{RELEASED} has a line that cannot be read: {line}")
        number(words[1])
        lines.append(words)
    return lines


def risen(name, version, entries):
    """A server that has the version keeps its file. So other bytes under a version that is out already would never reach it."""
    before, faults, new = [line for line in released() if line[0] == name], [], []
    for entry in entries:
        platform, equals, file = entry.partition("=")
        if not equals:
            raise Wrong(f"'{entry}' is not PLATFORM=FILE")
        line = (name, version, platform, hashlib.sha384(pathlib.Path(file).read_bytes()).hexdigest())
        for _, old, where, sha384 in before:
            if where == platform and (number(old) > number(version) or (old == version and sha384 != line[3])):
                faults.append(f"{platform}: version {old} is out" + (" with other bytes" if old == version else ""))
        if line not in before:
            new.append(" ".join(line))
    if faults:
        raise Wrong(f"{name} {version} would not replace what servers have. Raise the version in its Cargo.toml:\n  " + "\n  ".join(faults))
    print("\n".join(new))


def not_written_down(program, folder, listed):
    """The files of this release that RELEASED does not name yet, though the next release is compared with it."""
    known, parts, left = {line[2:] + line[:1] for line in released()}, BY_VERSION.get(program, {}), []
    for platform, name, *_ in listed:
        part, _, rest = platform.partition("-")
        if part in parts and (rest, hashlib.sha384((folder / name).read_bytes()).hexdigest(), parts[part]) not in known:
            left.append(name)
    return left


def manifest_files(text):
    """(platform, name, sha256, size, level) of each file line."""
    files = []
    for line in text.splitlines():
        words = line.split(" ")
        if words[0] == "file":
            if len(words) not in (5, 6):
                raise Wrong(f"the manifest has a file line that cannot be read: {line}")
            files.append((words[1], words[2], words[3], int(words[4]), words[5] if len(words) == 6 else ""))
    if not files:
        raise Wrong("the manifest lists no file")
    return files


def rows(out, program, version, serial, commit):
    known, folder, made, records = targets(), out / program, [], []
    listed = manifest_files((folder / "manifest").read_text())
    for platform, name, sha256, size, level in listed:
        data = (folder / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != sha256 or len(data) != size:
            raise Wrong(f"{name} is not the file of the manifest")
        made.append({"name": program, "version": serial, "target": target_of(platform, level, known), "file": name, "path": str((folder / name).resolve()),
                     "smoke": f"{program} {version}, serial {serial}, built from {commit}"})
        system = platform.split("-")[-1]
        if program == "azci" and system in ("linux", "macos"):
            record = folder / f"{name}.release"
            record.write_text(f"azlin-azci-program 1\nos {system}\narch {platform.split('-')[0]}\nbytes {len(data)}\nsha384 {hashlib.sha384(data).hexdigest()}\n")
            records.append(record.name)
    for kind in ("manifest", "manifest.sig"):
        made.append({"name": f"{program}-install", "version": serial, "target": kind, "file": f"{program}-{kind}-{serial}", "path": str((folder / kind).resolve()),
                     "smoke": f"the {kind} of {program} {version}, serial {serial}"})
    (out / "rows.json").write_text(json.dumps({"repo": "https://github.com/fschutt/azul", "commit": commit, "ref": "master", "rows": made}, indent=1) + "\n")
    (out / "to-sign.txt").write_text("".join(f"{program}/{name}\n" for name in ["manifest", *records]))
    print(f"{len(made)} rows ({len(listed)} files, the manifest and its signature), {1 + len(records)} files to sign")


def download(address, sha256, size):
    """One download, whole, with nothing kept: (Got, what to say of it)."""
    digest, count = hashlib.sha256(), 0
    try:
        with urllib.request.urlopen(urllib.request.Request(address, headers={"User-Agent": "azlin-release-check"}), timeout=100) as answer:
            while block := answer.read(1 << 20):
                digest.update(block)
                count += len(block)
    except urllib.error.HTTPError as error:
        return Got.REFUSED, f"status {error.code}"
    except http.client.IncompleteRead:
        return Got.SHORT, f"after {count} of {size} bytes"
    except OSError as error:
        return (Got.SHORT, f"after {count} of {size} bytes ({error})") if count else (Got.NO_ANSWER, str(error))
    if count != size:
        return (Got.SHORT if count < size else Got.LONG), f"{count} of {size} bytes"
    return (Got.SAME, f"{count} bytes") if digest.hexdigest() == sha256 else (Got.OTHER, f"sha256 {digest.hexdigest()}, wanted {sha256}")


def fetched(out, program, address, pause=5):
    folder, bad = out / program, 0
    wanted = [(kind, hashlib.sha256(data).hexdigest(), len(data)) for kind in ("manifest", "manifest.sig") for data in [(folder / kind).read_bytes()]]
    listed = manifest_files((folder / "manifest").read_text())
    wanted += [(name, sha256, size) for _, name, sha256, size, _ in listed]
    for name, sha256, size in wanted:
        for turn in range(TRIES):
            got, words = download(f"{address}/{program}/{name}", sha256, size)
            match got:
                case Got.SAME | Got.OTHER | Got.LONG:
                    break
                case Got.SHORT | Got.REFUSED | Got.NO_ANSWER:  # a fault on the way, or a file that the store does not show yet
                    if turn + 1 < TRIES:
                        time.sleep(pause)
        bad += got is not Got.SAME
        print(f"{'ok  ' if got is Got.SAME else 'BAD '} {name}: {got.value}, {words}", flush=True)
    if bad:
        raise Wrong(f"{bad} of {len(wanted)} files of {program} do not reach a visitor as they were made")
    if left := not_written_down(program, folder, listed):
        raise Wrong(f"every file reaches a visitor, and {RELEASED} does not name {', '.join(left)}: commit the lines that `risen` printed")
    print(f"{program}: all {len(wanted)} files reach a visitor as they were made")


def main(argv):
    try:
        match argv:
            case ["whole", program, _, *_]:
                whole(program, argv[2:])
            case ["risen", name, version, _, *_]:
                risen(name, version, argv[3:])
            case ["rows", out, program, version, serial, commit]:
                rows(pathlib.Path(out), program, version, serial, commit)
            case ["fetched", out, program]:
                fetched(pathlib.Path(out), program, ADDRESS)
            case ["fetched", out, program, address]:
                fetched(pathlib.Path(out), program, address.rstrip("/"))
            case _:
                print(__doc__, file=sys.stderr)
                return 2
    except (Wrong, OSError) as error:
        print(f"release_rows.py: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
