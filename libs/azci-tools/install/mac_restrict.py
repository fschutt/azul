#!/usr/bin/env python3
"""mac_restrict.py: the flag `restrict` in the signature of azci for the Mac.

  mac_restrict.py sign FILE    sets it in the ad hoc signature that the linker of rustc makes for arm64, and in no other
  mac_restrict.py check FILE   reads it back: exit 0 when every signature of the file has it, 1 when not

With the flag the kernel of a Mac leaves the environment of the program out of what other programs of the same user are told of it, and azci holds
tokens there. An ad hoc signature is a list of digests that nobody signed, so its flags can be written on any system. A signature with a certificate
is refused: there the flag is given when it is signed (codesign -o runtime,restrict, rcodesign --code-signature-flags restrict), and `check`
reads it all the same. Neither proves that macOS keeps the file: `codesign --verify FILE` on a Mac says that.
"""

import struct
import sys

ADHOC, RESTRICT, LINKER_SIGNED = 0x2, 0x800, 0x20000
FAT, FAT_64, THIN_64 = 0xCAFEBABE, 0xCAFEBABF, 0xFEEDFACF
LC_CODE_SIGNATURE = 0x1D
SUPERBLOB, DIRECTORY, CMS = 0xFADE0CC0, 0xFADE0C02, 0xFADE0B01


class Strange(Exception):
    """The file is not what this program reads."""


def number(data, at, order=">"):
    if at < 0 or at + 4 > len(data):
        raise Strange("it ends in the middle")
    return struct.unpack_from(order + "I", data, at)[0]


def programs(data):
    """Where the program of each processor begins."""
    magic = number(data, 0)
    if magic in (FAT, FAT_64):
        size, long = (20, False) if magic == FAT else (32, True)
        return [struct.unpack_from(">Q", data, 8 + n * size + 8)[0] if long else number(data, 8 + n * size + 8) for n in range(number(data, 4))]
    if number(data, 0, "<") == THIN_64:
        return [0]
    raise Strange("it is no program for a Mac")


def signature(data, begin):
    """Where the directories of the signature are, and whether a certificate signed them."""
    if number(data, begin, "<") != THIN_64:
        raise Strange("a part of it is no 64-bit program")
    at, blob = begin + 32, None
    for _ in range(number(data, begin + 16, "<")):
        kind, size = number(data, at, "<"), number(data, at + 4, "<")
        if kind == LC_CODE_SIGNATURE:
            blob = begin + number(data, at + 8, "<")
        if size < 8:
            raise Strange("a load command has no length")
        at += size
    if blob is None:
        raise Strange("it has no signature")
    if number(data, blob) != SUPERBLOB:
        raise Strange("its signature is of no known kind")
    directories, certificate = [], False
    for n in range(number(data, blob + 8)):
        part = blob + number(data, blob + 12 + 8 * n + 4)
        magic = number(data, part)
        if magic == DIRECTORY:
            directories.append(part)
        elif magic == CMS and number(data, part + 4) > 8:
            certificate = True
    if not directories:
        raise Strange("its signature has no list of digests")
    return directories, certificate


def sign(data):
    data = bytearray(data)
    for begin in programs(data):
        directories, certificate = signature(data, begin)
        for at in directories:
            flags = number(data, at + 12)
            if certificate or not flags & ADHOC:
                raise Strange("it is signed with a certificate: sign it again with the flag restrict")
            struct.pack_into(">I", data, at + 12, (flags | RESTRICT) & ~LINKER_SIGNED)
    return bytes(data)


def has_it(data):
    found = [number(data, at + 12) for begin in programs(data) for at in signature(data, begin)[0]]
    return bool(found) and all(flags & RESTRICT for flags in found)


def main(args):
    if len(args) != 2 or args[0] not in ("sign", "check"):
        print(__doc__, file=sys.stderr)
        return 2
    word, name = args
    try:
        with open(name, "rb") as file:
            data = file.read()
        if word == "sign":
            data = sign(data)
            with open(name, "r+b") as file:
                file.write(data)
            with open(name, "rb") as file:
                data = file.read()
        good = has_it(data)
    except (Strange, struct.error) as why:
        print(f"mac_restrict.py: {name}: {why}", file=sys.stderr)
        return 1
    print(f"{name}: the signature {'has' if good else 'does not have'} the flag restrict")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
