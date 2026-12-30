#!/usr/bin/env python3
"""Writes suffixes.txt, pictures.txt, capitals.txt and plain.txt. The first three come from the two official files, the
last from the Unicode tables of the Python that runs this (17.0 for the file beside this script).

    python3 -I make.py public_suffix_list.dat confusables.txt OUT_DIR

Sources, and the versions the files beside this script were made from:
- https://publicsuffix.org/list/public_suffix_list.dat (MPL-2.0), version 2026-12-21_16-46-42_UTC,
  SHA-256 1a44644a4d99f2f1511b738c42da2599e35055631431a7203f7c4dd9c60cb5ac
- https://www.unicode.org/Public/18.0.0/security/confusables.txt (Unicode-3.0), version 18.0.0,
  SHA-256 6ed3ee967c9dfdf6677d563c9985182fbc50a2efb7d6059cd57b2e2ce18f5b92
"""
import hashlib
import re
import sys
import unicodedata
from pathlib import Path


def suffixes(raw: bytes) -> str:
    text = raw.decode("utf-8")
    version = re.search(r"// VERSION: (\S+)", text).group(1)
    rules, private = {}, False
    for line in text.splitlines():
        line = line.strip()
        if "===BEGIN PRIVATE DOMAINS===" in line:
            private = True
        if not line or line.startswith("//"):
            continue
        rule = unicodedata.normalize("NFC", line.split()[0].lower())
        rules.setdefault(rule, private)
    lines = sorted((r + (" p" if p else "") for r, p in rules.items()), key=lambda l: l.encode("utf-8"))
    head = [
        "This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0. If a copy of the MPL was not",
        "distributed with this file, You can obtain one at https://mozilla.org/MPL/2.0/.",
        "The rules of the Public Suffix List (https://publicsuffix.org/list/), sorted by bytes, without the comments;",
        "` p` marks a rule of the private part: a company that lets others have names below its own.",
        f"Version {version}, SHA-256 of the source {hashlib.sha256(raw).hexdigest()}.",
    ]
    return "\n".join(head) + "\n\n" + "\n".join(lines) + "\n"


def prototypes(raw: bytes) -> dict:
    """The table of confusables.txt: a character, and what it looks like."""
    table = {}
    for line in raw.decode("utf-8-sig").splitlines():
        line = line.split("#")[0].strip()
        if line:
            source, target = (part.strip() for part in line.split(";")[:2])
            table[chr(int(source, 16))] = "".join(chr(int(c, 16)) for c in target.split())
    return table


def looks_like(table: dict, text: str, small: bool) -> str:
    """What `text` looks like: the prototypes until nothing changes, `small`: of the small letters."""
    for _ in range(8):
        parts = unicodedata.normalize("NFD", text)
        new = unicodedata.normalize("NFD", "".join(table.get(c, c) for c in parts))
        new = new.lower() if small else new
        if new == text:
            break
        text = new
    return text


def capitals(raw: bytes) -> str:
    table = prototypes(raw)
    small_capital = "LATIN LETTER SMALL CAPITAL "

    def plain_letter(c: str) -> str:
        name = unicodedata.name(c, "")
        letter = name.removeprefix(small_capital)
        return letter.lower() if name.startswith(small_capital) and len(letter) == 1 else c.lower()

    lines = []
    for code in range(0x80, 0x323B0):
        if 0xD800 <= code < 0xE000 or 0xAC00 <= code < 0xD7A4:
            continue
        c = chr(code)
        if unicodedata.category(c)[0] not in "LN":
            continue
        seen = "".join(plain_letter(t) for t in looks_like(table, c, False))
        letters = [t for t in seen if not unicodedata.combining(t)]
        if not letters or not all(t.isascii() and t.isalnum() for t in letters):
            continue
        # (an m is written rn in pictures.txt)
        if looks_like(table, seen, True) != looks_like(table, c.lower(), True):
            lines.append(f"{code:05x} " + " ".join(f"{ord(t):x}" for t in seen))
    head = [
        "What a letter looks like as it is written, where its small letter looks like something else: a Greek Eta is an H, and",
        "the small one an n. The prototypes of Unicode TR39, and a small capital is its letter; only where that is a plain letter",
        "or digit, in lower case, with its accents.",
        "Copyright (c) 1991-2026 Unicode, Inc. Unicode-3.0, see LICENSE-UNICODE.txt",
        f"confusables.txt 18.0.0, SHA-256 of the source {hashlib.sha256(raw).hexdigest()}.",
    ]
    return "\n".join(head) + "\n\n" + "\n".join(lines) + "\n"


def pictures(raw: bytes) -> str:
    table = prototypes(raw)
    lines = []
    for code in range(0x30, 0x323B0):
        if 0xD800 <= code < 0xE000 or 0xAC00 <= code < 0xD7A4:
            continue
        c = chr(code)
        if unicodedata.category(c) not in ("Ll", "Lo", "Lm", "Mn", "Mc", "Nd", "Nl", "Pd") or c.lower() != c:
            continue
        seen = looks_like(table, c, True)
        if seen != c and seen:
            lines.append(f"{code:05x} " + " ".join(f"{ord(t):x}" for t in seen))
    head = [
        "What each letter, digit or mark looks like, in lower case: the prototypes of Unicode TR39 applied until nothing changes.",
        "Copyright (c) 1991-2026 Unicode, Inc. Unicode-3.0, see LICENSE-UNICODE.txt",
        f"confusables.txt 18.0.0, SHA-256 of the source {hashlib.sha256(raw).hexdigest()}.",
    ]
    return "\n".join(head) + "\n\n" + "\n".join(lines) + "\n"


def plain() -> str:
    lines = []
    for code in range(0x80, 0x20000):
        c = chr(code)
        # lower case, not case folding: a browser keeps the sharp s, straße.de is not strasse.de
        text = unicodedata.normalize("NFKC", c).lower()
        if text != c and re.fullmatch(r"[a-z0-9-]+", text):
            lines.append(f"{code:05x} {text}")
    head = [
        "Letters and digits that a browser turns into plain ones before it looks a name up: full width, circled,",
        "mathematical, Roman numerals (compatibility decomposition of Unicode in lower case, where the result is ASCII).",
        "Copyright (c) 1991-2026 Unicode, Inc. Unicode-3.0, see LICENSE-UNICODE.txt",
        f"Unicode {unicodedata.unidata_version}.",
    ]
    return "\n".join(head) + "\n\n" + "\n".join(lines) + "\n"


if __name__ == "__main__":
    out = Path(sys.argv[3])
    (out / "suffixes.txt").write_text(suffixes(Path(sys.argv[1]).read_bytes()), encoding="utf-8")
    (out / "pictures.txt").write_text(pictures(Path(sys.argv[2]).read_bytes()), encoding="utf-8")
    (out / "capitals.txt").write_text(capitals(Path(sys.argv[2]).read_bytes()), encoding="utf-8")
    (out / "plain.txt").write_text(plain(), encoding="utf-8")
