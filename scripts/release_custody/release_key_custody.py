"""Offline copy of the release signing key in three parts; any two parts restore it, one part says nothing.

The owner starts it with release_key_split.sh, release_key_check.sh or release_key_restore.sh. Guide: KEY_CUSTODY.md.

Sharing: Shamir 2 of 3 over GF(256) (polynomial 0x11B), one random coefficient for each byte of the secret, the same
construction as libs/crypto/src/shamir.rs; the known answers of its tests hold here (test_release_key_custody.py).

A part is 90 bytes: version (1), number (1), key id (16), set id (4, random, the same in the parts of one run), share (64),
checksum (4, SHA-256 over the 86 bytes before it). Every field but the share is public or random, and the checksum is
taken over the part, never over the secret. As text it is 144 characters of base32 in Crockford's alphabet: 9 lines of 16
characters and 4 check characters. The check of a line covers the lines above it too, so a line of another part is refused.

Joining two parts x1, y1 and x2, y2 by hand: secret byte = y1 * x2/(x1+x2) + y2 * x1/(x1+x2) in GF(256), where + is XOR. The secret
is the Ed25519 seed (32 bytes), then the ML-DSA-87 seed (32 bytes).

The Android signing key has no parts of its own: `backup-android` writes it into one encrypted file that two parts open. The file is
sealed under the SECOND secret of the parts, the random coefficients of the split: (y1+y2)/(x1+x2) for each byte. Two parts give it, and
so does one part with the release key. It is not derived from the release key itself, for two reasons. An item of the release key that was
made before 29 December 2026 may be one that every program of the owner's account gets without a question, while macOS asks for the Android
key each time; next to a file under a derived key that question would be worth nothing. And whoever steals the release key could open every copy of the file ever made, also
after a change of the release key. The second secret lies in no keychain. The price: new parts need a new file, and an old file stays open
to whoever has two old parts, or one old part and the release key. So every copy of an old file is destroyed with the old parts.
The file is text, each line ends with one line feed. The last line is the word `sealed`, a space and the box of azlin_keybox
(libs/crypto/examples) in base64: AZX header (24 bytes), nonce (24), XChaCha20 ciphertext, Poly1305 tag (16). Inside is the text of the
keychain item: the PKCS #8 form of the RSA key in base64. The key of the box is the first 32 bytes of HKDF-SHA-512 with the salt `azul-crypto/1 kdf`, the input 8-byte big
endian length (64) and second secret, and the info `azlin-release/key-backup/v1`; the associated data is the AZX header and every line
above the box with its line feed: format, release key, set, date, and the certificate with its SHA-256.

The secret and the parts stay in the memory of this process. Python cannot promise to erase every copy in memory; the
process is short, writes no core dump, and macOS encrypts its swap. A program receives them on its standard input, never in its
arguments or its environment. azlin_sign reads its key from a file only: for that one call the key is in a file without a name
on a RAM disk. A part that was given out is read back from its sheet or stick before it counts.
"""

import argparse
import base64
import binascii
import contextlib
import datetime
import fcntl
import hashlib
import hmac
import http.client
import ipaddress
import os
import plistlib
import re
import resource
import select
import signal
import ssl
import struct
import subprocess
import sys
import tempfile
import termios
import textwrap
import time
import tty
import urllib.parse

HERE = os.path.dirname(os.path.abspath(__file__))

KEY_ID = "1a9e268c5af935350ebc53b30fe02efd"
KEY_NAME = "release key"  # on the sheets and in the sentences; release_root.py makes parts of the root key with the same code
RESTORE_WITH = "release_key_restore.sh"
ACCOUNT = "azlin-release"
SERVICE = "azlin-release-signing-key-suite3"
PUBLIC_FILE = os.path.join(HERE, "release_public_key_suite3.hex")
ANDROID_SERVICE = "azlin-android-signing-key"  # the item of scripts/android/release_sign.py
CERTIFICATES = (  # where the Android certificate lies, in the repository and beside the owner's copy of the tools
    os.path.join(HERE, "..", "android", "azlin-android-release.pem"),
    os.path.join(HERE, "..", "scratch-2026-12-12", "go-live", "android-tools", "azlin-android-release.pem"),
)
SIGNER_FOLDER = os.path.join(HERE, "..", "scratch-2026-12-12", "relkey-build2-0615", "remote-macOS", "target", "release", "examples")
SIGNER_SHA256 = {  # of the programs in SIGNER_FOLDER, the ones that made the key
    "azlin_sign": "8cfc646fb5e043ecfca7d93137fea125cb6aadcdccd28011516bb4e2533a8d35",
    "azlin_verify": "cd0cea11ea2dd3da30775cc4907fc9cb25eb47e79bc826663240f60f15f7aedf",
}

SECRET_BYTES = 64
PARTS = 3
VERSION = 1
PART_BYTES = 90
LINES = 9
LINE_DATA = 16
LINE_CHECK = 4
QR_PREFIX = "AZPART1:"
STICK_SUFFIX = ".azkeypart"
MOST_FILE_BYTES = 16384

SECURITY = "/usr/bin/security"
DISKUTIL = "/usr/sbin/diskutil"
HDIUTIL = "/usr/bin/hdiutil"
IPPFIND = "/usr/bin/ippfind"
CLANG = "/usr/bin/clang"
OPENSSL = "/usr/bin/openssl"
PS = "/bin/ps"
CAFFEINATE = "/usr/bin/caffeinate"
FDESETUP = "/usr/bin/fdesetup"
DEFAULTS = "/usr/bin/defaults"

IDLE_SECONDS = 20 * 60
ENDINGS = (signal.SIGINT, signal.SIGQUIT, signal.SIGTERM, signal.SIGHUP)


class Stop(Exception):
    """Ends the program with a sentence for the owner. Never holds a byte of a secret or of a part."""


class PartError(Exception):
    """Something is refused; the owner can try again."""


class Back(Exception):
    """The owner wants the menu again."""


def wipe(buffer):
    for i in range(len(buffer)):
        buffer[i] = 0


# --- GF(256) and the split -----------------------------------------------------------------------------------------


def gf_mul(a, b):
    """The product in GF(256) modulo 0x11B; no table and no branch depends on a or b."""
    product = 0
    for _ in range(8):
        product ^= a & -(b & 1)
        carry = -(a >> 7)
        a = ((a << 1) & 0xFF) ^ (0x1B & carry)
        b >>= 1
    return product


def gf_inv(a):
    """a to the power 254: the inverse of a, and 0 for 0."""
    result, power = 1, a
    for bit in range(8):
        if (254 >> bit) & 1:
            result = gf_mul(result, power)
        power = gf_mul(power, power)
    return result


def split_secret(secret, draw=os.urandom):
    """Three shares y(1), y(2), y(3) of `secret`: y(x) = secret + c * x with one fresh random c for each byte.

    c takes all 256 values, 0 too: only then does a share say nothing about the secret.
    """
    coefficients = bytearray(draw(len(secret)))
    if len(coefficients) != len(secret) or not secret:
        raise Stop("the random source of the system gave too few bytes: nothing was made")
    shares = [bytearray(gf_mul(c, x) ^ s for s, c in zip(secret, coefficients)) for x in range(1, PARTS + 1)]
    wipe(coefficients)
    return shares


def second_secret(secret, part):
    """The coefficients of the split: what two parts know besides the secret. y = secret + c * x, so c = (y + secret) / x."""
    inverse = gf_inv(part.number)
    return bytearray(gf_mul(y ^ s, inverse) for y, s in zip(part.share, secret))


def join_shares(x1, y1, x2, y2):
    """The value at 0 of the line through two shares."""
    if x1 == x2 or not x1 or not x2 or len(y1) != len(y2):
        raise PartError("these two parts cannot be joined")
    inverse = gf_inv(x1 ^ x2)
    w1, w2 = gf_mul(x2, inverse), gf_mul(x1, inverse)
    return bytearray(gf_mul(a, w1) ^ gf_mul(b, w2) for a, b in zip(y1, y2))


# --- a part as text ------------------------------------------------------------------------------------------------

ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
DIGIT = {c: i for i, c in enumerate(ALPHABET)}
DIGIT.update({"O": 0, "I": 1, "L": 1})


def to_base32(data):
    value, count = int.from_bytes(data, "big"), len(data) * 8 // 5
    return "".join(ALPHABET[(value >> (5 * (count - 1 - i))) & 31] for i in range(count))


def from_base32(text):
    value = 0
    for c in text:
        value = value << 5 | DIGIT[c]
    return value.to_bytes(len(text) * 5 // 8, "big")


def plain(text):
    """Typed text in the one spelling: capitals, no spaces or hyphens, 0 for O, 1 for I and L."""
    out = []
    for c in text.upper():
        if c in " -\t\r\n":
            continue
        if c not in DIGIT:
            raise PartError("the character %s does not occur in a part%s" % (c if c.isprintable() else "you typed", ": it is probably a V" if c == "U" else ""))
        out.append(ALPHABET[DIGIT[c]])
    return "".join(out)


def line_check(number, data_so_far):
    digest = hashlib.sha256(b"azlin key part line 1\0" + bytes([number]) + data_so_far.encode("ascii")).digest()
    value = int.from_bytes(digest[:3], "big") >> 4
    return "".join(ALPHABET[(value >> shift) & 31] for shift in (15, 10, 5, 0))


class Part:
    def __init__(self, number, key_id, set_id, share):
        self.number, self.key_id, self.set_id, self.share = number, key_id, set_id, share

    def text(self):
        body = bytes([VERSION, self.number]) + bytes.fromhex(self.key_id) + self.set_id + bytes(self.share)
        return to_base32(body + part_checksum(body))

    def lines(self):
        """The nine lines: the data and, at the end, the four check characters."""
        text = self.text()
        ends = range(LINE_DATA, LINE_DATA * LINES + 1, LINE_DATA)
        return [text[end - LINE_DATA:end] + line_check(n, text[:end]) for n, end in enumerate(ends, 1)]

    def set_name(self):
        return self.set_id.hex().upper()


def make_parts(secret, key_id, draw=os.urandom):
    """The three parts of `secret`; the set id is a draw of its own."""
    set_id = draw(4)
    parts = [Part(n, key_id, set_id, share) for n, share in enumerate(split_secret(secret, draw), 1)]
    for a, b in ((0, 1), (0, 2), (1, 2)):  # as they are read from paper
        a, b = (part_from_text(parts[i].text()) for i in (a, b))
        if not hmac.compare_digest(join_shares(a.number, a.share, b.number, b.share), secret):
            raise Stop("the parts do not give the key back: nothing was given out")
    return parts


def part_checksum(body):
    return hashlib.sha256(b"azlin key part 1\0" + body).digest()[:4]


def part_from_text(text):
    """The part of 144 characters."""
    raw = from_base32(text)
    if raw[0] != VERSION:
        raise PartError("this part was made by another version of the program (%d)" % raw[0])
    body, checksum = raw[:-4], raw[-4:]
    if part_checksum(body) != checksum:
        raise PartError("the checksum of the part does not match: a character is wrong")
    if not 1 <= body[1] <= PARTS:
        raise PartError("the number of the part is not 1, 2 or 3")
    return Part(body[1], body[2:18].hex(), body[18:22], bytearray(body[22:]))


def line_data(number, typed, data_so_far):
    """The 16 characters of data of a typed line, after its check."""
    line = plain(typed)
    if len(line) == LINE_DATA + LINE_CHECK + 1 and line[0] == str(number):
        line = line[1:]  # the number of the line was typed too
    if len(line) != LINE_DATA + LINE_CHECK:
        raise PartError("a line has 5 groups of 4 characters, this one has %d characters" % len(line))
    data, check = line[:LINE_DATA], line[LINE_DATA:]
    if line_check(number, data_so_far + data) != check:
        raise PartError("line %d is not right. Compare 8 and B, 5 and S, 2 and Z. Is it line %d, and still the same sheet?" % (number, number))
    return data


def part_from_qr(payload):
    payload = payload.strip().upper()
    if not payload.startswith(QR_PREFIX):
        raise PartError("this QR code is not one of a key part")
    text = plain(payload[len(QR_PREFIX):])
    if len(text) != LINE_DATA * LINES:
        raise PartError("the QR code of the part is not complete")
    return part_from_text(text)


def part_from_page(page):
    """The part in the text of a page (the file on a stick)."""
    data = ""
    for line in page.splitlines():
        match = re.match(r"^\s*([1-9])((?:\s+[0-9A-Za-z]{4}){5})\s*$", line)
        if match and int(match.group(1)) == len(data) // LINE_DATA + 1:
            data += line_data(int(match.group(1)), match.group(2), data)
    if len(data) != LINE_DATA * LINES:
        raise PartError("the file holds no complete part")
    return part_from_text(data)


def grouped(line):
    groups = [line[i:i + 4] for i in range(0, len(line), 4)]
    return " ".join(groups[:4]) + "   " + groups[4]


def page_text(part, date):
    """The page of a part as plain text (the file on a stick)."""
    rows = ["%d   %s" % (n, grouped(line)) for n, line in enumerate(part.lines(), 1)]
    return "\n".join([
        "Azlin %s, part %d of %d" % (KEY_NAME, part.number, PARTS),
        "Any two parts restore the key. This part alone reveals nothing.",
        "Key id %s   Set %s   %s" % (part.key_id, part.set_name(), date),
        "",
    ] + rows + [
        "",
        "Restore: %s, folder scripts/release_custody, Azlin sources" % RESTORE_WITH,
        "",
    ])


def check_member(part, others, key_id, set_name=None):
    """Refuses a part that does not belong to the release key, to the set wanted or to the parts already read."""
    if part.key_id != key_id:
        raise PartError("this part belongs to the key %s, the %s is %s" % (part.key_id, KEY_NAME, key_id))
    if set_name and part.set_name() != set_name:
        raise PartError("the file was made with set %s, this part is of set %s" % (set_name, part.set_name()))
    for other in others:
        if other.set_id != part.set_id:
            raise PartError("this part is of another run (set %s). A part of set %s is needed" % (part.set_name(), other.set_name()))
        if other.number == part.number:
            raise PartError("this is part %d again: a different part is needed" % part.number)


# --- the QR code (ISO/IEC 18004: version 8, level Q, alphanumeric; up to 157 characters) -----------------------------

QR_SIZE = 49
QR_BLOCKS = (18, 18, 18, 18, 19, 19)
QR_CORRECTION = 22
QR_CHARS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:"
QR_MASKS = (
    lambda x, y: (x + y) % 2 == 0,
    lambda x, y: y % 2 == 0,
    lambda x, y: x % 3 == 0,
    lambda x, y: (x + y) % 3 == 0,
    lambda x, y: (x // 3 + y // 2) % 2 == 0,
    lambda x, y: x * y % 2 + x * y % 3 == 0,
    lambda x, y: (x * y % 2 + x * y % 3) % 2 == 0,
    lambda x, y: ((x + y) % 2 + x * y % 3) % 2 == 0,
)


def qr_field_mul(a, b):
    product = 0
    for i in range(7, -1, -1):
        product = (product << 1) ^ ((product >> 7) * 0x11D)
        product ^= ((b >> i) & 1) * a
    return product


def qr_codewords(text):
    capacity = sum(QR_BLOCKS) * 8
    bits = "0010" + format(len(text), "09b")
    for i in range(0, len(text), 2):
        pair = [QR_CHARS.index(c) for c in text[i:i + 2]]
        bits += format(pair[0] * 45 + pair[1], "011b") if len(pair) == 2 else format(pair[0], "06b")
    if len(bits) > capacity:
        raise ValueError("the text is too long for the QR code")
    bits += "0" * min(4, capacity - len(bits))
    bits += "0" * (-len(bits) % 8)
    data = [int(bits[i:i + 8], 2) for i in range(0, len(bits), 8)]
    data += [(0xEC, 0x11)[i % 2] for i in range(sum(QR_BLOCKS) - len(data))]

    divisor, root = [0] * (QR_CORRECTION - 1) + [1], 1
    for _ in range(QR_CORRECTION):
        divisor = [qr_field_mul(c, root) ^ (divisor[i + 1] if i + 1 < QR_CORRECTION else 0) for i, c in enumerate(divisor)]
        root = qr_field_mul(root, 2)
    blocks, corrections, at = [], [], 0
    for size in QR_BLOCKS:
        block = data[at:at + size]
        at += size
        rest = [0] * QR_CORRECTION
        for value in block:
            factor = value ^ rest.pop(0)
            rest.append(0)
            rest = [r ^ qr_field_mul(d, factor) for r, d in zip(rest, divisor)]
        blocks.append(block)
        corrections.append(rest)
    out = [block[i] for i in range(max(QR_BLOCKS)) for block in blocks if i < len(block)]
    return out + [rest[i] for i in range(QR_CORRECTION) for rest in corrections]


def qr_penalty(m):
    score, size = 0, QR_SIZE
    for rows in (m, [list(column) for column in zip(*m)]):
        for row in rows:
            run = 1
            for i in range(1, size + 1):
                if i < size and row[i] == row[i - 1]:
                    run += 1
                else:
                    score += run - 2 if run >= 5 else 0
                    run = 1
            text = "".join("1" if v else "0" for v in row)
            for i in range(size - 10):
                score += 40 if text[i:i + 11] in ("10111010000", "00001011101") else 0
    for y in range(size - 1):
        for x in range(size - 1):
            score += 3 if m[y][x] == m[y][x + 1] == m[y + 1][x] == m[y + 1][x + 1] else 0
    dark = sum(sum(row) for row in m)
    return score + abs(dark * 20 - size * size * 10) // (size * size) * 10


def qr_matrix(text):
    """The modules of the QR code of `text`, rows of booleans (True is dark)."""
    size = QR_SIZE
    m = [[False] * size for _ in range(size)]
    fixed = [[False] * size for _ in range(size)]

    def put(x, y, dark):
        m[y][x], fixed[y][x] = bool(dark), True

    for i in range(size):
        put(6, i, i % 2 == 0)
        put(i, 6, i % 2 == 0)
    for cx, cy in ((3, 3), (size - 4, 3), (3, size - 4)):
        for dy in range(-4, 5):
            for dx in range(-4, 5):
                if 0 <= cx + dx < size and 0 <= cy + dy < size:
                    put(cx + dx, cy + dy, max(abs(dx), abs(dy)) not in (2, 4))
    centres = (6, 24, 42)
    for cx in centres:
        for cy in centres:
            if (cx, cy) not in ((6, 6), (6, 42), (42, 6)):
                for dy in range(-2, 3):
                    for dx in range(-2, 3):
                        put(cx + dx, cy + dy, max(abs(dx), abs(dy)) != 1)

    def put_format(mask):
        rest = data = 0b11 << 3 | mask
        for _ in range(10):
            rest = (rest << 1) ^ ((rest >> 9) * 0x537)
        bits = (data << 10 | rest) ^ 0x5412
        bit = lambda i: bits >> i & 1
        for i in range(6):
            put(8, i, bit(i))
        put(8, 7, bit(6))
        put(8, 8, bit(7))
        put(7, 8, bit(8))
        for i in range(9, 15):
            put(14 - i, 8, bit(i))
        for i in range(8):
            put(size - 1 - i, 8, bit(i))
        for i in range(8, 15):
            put(8, size - 15 + i, bit(i))
        put(8, size - 8, True)

    put_format(0)
    rest = 8
    for _ in range(12):
        rest = (rest << 1) ^ ((rest >> 11) * 0x1F25)
    for i in range(18):
        dark = (8 << 12 | rest) >> i & 1
        put(size - 11 + i % 3, i // 3, dark)
        put(i // 3, size - 11 + i % 3, dark)

    words = qr_codewords(text)
    at = 0
    for right in (*range(size - 1, 6, -2), 5, 3, 1):
        for step in range(size):
            for x in (right, right - 1):
                y = size - 1 - step if (right + 1) & 2 == 0 else step
                if not fixed[y][x] and at < len(words) * 8:
                    m[y][x] = bool(words[at >> 3] >> (7 - (at & 7)) & 1)
                    at += 1
    best = None
    data = [row[:] for row in m]
    for mask, rule in enumerate(QR_MASKS):
        for y in range(size):
            for x in range(size):
                if not fixed[y][x]:
                    m[y][x] = data[y][x] ^ rule(x, y)
        put_format(mask)
        score = qr_penalty(m)
        if best is None or score < best[0]:
            best = (score, [row[:] for row in m])
    return best[1]


# --- the page as PDF ------------------------------------------------------------------------------------------------


def page_pdf(part, date):
    """One A4 page with the text, the QR code and what it is, made in memory."""
    out = []

    def text(x, y, size, font, words):
        escaped = words.replace("\\", "\\\\").replace("(", "\\(").replace(")", "\\)")
        out.append("BT /%s %s Tf %s %s Td (%s) Tj ET" % (font, size, x, y, escaped))

    text(50, 780, 22, "B", "Azlin %s: part %d of %d" % (KEY_NAME, part.number, PARTS))
    text(50, 755, 10, "H", "Any two parts restore the key. This part alone reveals nothing. Do not photograph, scan or copy it.")
    text(50, 738, 10, "H", "Zwei beliebige Teile ergeben den Schlüssel. Dieser Teil allein verrät nichts. Nicht fotografieren oder kopieren.")
    text(50, 710, 10, "H", "Key id %s     Set %s     %s" % (part.key_id, part.set_name(), date))
    for n, line in enumerate(part.lines(), 1):
        text(60, 706 - 27 * n, 17, "C", "%d   %s" % (n, grouped(line)))
    module, left, top = 3.6, 60, 425
    for y, row in enumerate(qr_matrix(QR_PREFIX + part.text())):
        for x, dark in enumerate(row):
            if dark:
                out.append("%.2f %.2f %.2f %.2f re" % (left + x * module, top - (y + 1) * module, module, module))
    out.append("f")
    notes = (
        "Letters I, L, O and U do not occur: 0 is zero, 1 is one.",
        "Die Buchstaben I, L, O und U kommen nicht vor.",
        "",
        "Belongs to / Gehört zu (name, phone):",
        "",
        "______________________________________",
        "",
        "Restore / Wiederherstellen:",
        "%s, folder scripts/release_custody" % RESTORE_WITH,
        "of the Azlin source code (github.com/fschutt/azul)",
    )
    for i, words in enumerate(notes):
        text(265, 412 - 16 * i, 10, "H", words)
    layout = (
        "For a restore without the program: join the first 4 groups of the 9 lines (the 5th group is a check). Base32, digits",
        "0123456789ABCDEFGHJKMNPQRSTVWXYZ, high bits first, gives 90 bytes: version 1, number x, key id (16), set (4), y (64),",
        "checksum (4). Secret byte = y1 * x2/(x1+x2) + y2 * x1/(x1+x2) in GF(256) with the polynomial 0x11B, where + is XOR.",
        "The secret is the Ed25519 seed (32 bytes), then the ML-DSA-87 seed (32 bytes).",
    )
    for i, words in enumerate(layout):
        text(50, 190 - 12 * i, 8.5, "H", words)

    stream = "\n".join(out).encode("cp1252")
    fonts = "".join("/%s << /Type /Font /Subtype /Type1 /BaseFont /%s /Encoding /WinAnsiEncoding >> " % font for font in (("H", "Helvetica"), ("B", "Helvetica-Bold"), ("C", "Courier-Bold")))
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        ("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << %s>> >> /Contents 4 0 R >>" % fonts).encode("ascii"),
        b"<< /Length %d >>\nstream\n" % len(stream) + stream + b"\nendstream",
    ]
    pdf, offsets = b"%PDF-1.4\n", []
    for number, body in enumerate(objects, 1):
        offsets.append(len(pdf))
        pdf += b"%d 0 obj\n" % number + body + b"\nendobj\n"
    start = len(pdf)
    pdf += b"xref\n0 5\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % at for at in offsets)
    return pdf + b"trailer << /Size 5 /Root 1 0 R >>\nstartxref\n%d\n%%%%EOF\n" % start


# --- programs -------------------------------------------------------------------------------------------------------


def run(arguments, given=b"", timeout=120, keep=()):
    """Runs a program with `given` on its standard input and its output in memory. Returns (exit status, output)."""
    environment = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": os.path.expanduser("~"), "LC_ALL": "C"}
    try:
        done = subprocess.run(arguments, input=given, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, env=environment, timeout=timeout, pass_fds=keep)
    except (OSError, subprocess.TimeoutExpired):
        raise Stop("%s did not run" % os.path.basename(arguments[0])) from None
    return done.returncode, done.stdout


def try_run(arguments, given=b"", timeout=120):
    """The same for a program that may be missing: then the status is 127."""
    try:
        return run(arguments, given, timeout)
    except Stop:
        return 127, b""


def helper(mode, given=b"", timeout=180):
    """The helper beside this file, compiled for this call: `page` (PDF to JPEG), `read` (picture to QR text), `scan` (camera to QR text)."""
    frameworks = [word for name in ("AppKit", "AVFoundation", "Vision", "CoreMedia", "CoreVideo", "ImageIO") for word in ("-framework", name)]
    with tempfile.TemporaryDirectory(prefix="release-key-helper-") as folder:  # holds the program only
        program = os.path.join(folder, "helper")
        if try_run([CLANG, "-fobjc-arc", "-O1", "-o", program, os.path.join(HERE, "release_key_helper.m")] + frameworks)[0]:
            raise PartError("the helper for the camera and for pictures could not be built (xcode-select --install)")
        return try_run([program, mode], given, timeout)


@contextlib.contextmanager
def undisturbed():
    """Ctrl-C, a closed window and the like wait until the end of the block."""
    before = signal.pthread_sigmask(signal.SIG_BLOCK, ENDINGS)
    try:
        yield
    finally:
        signal.pthread_sigmask(signal.SIG_SETMASK, before)


# --- printing: straight to the printer, never through the print queue of macOS --------------------------------------
# The queue (CUPS) keeps the page in clear in /private/var/spool/cups while it prints, and for a day after it. Here the page goes
# from memory over TLS to the printer itself. A printer cannot prove who it is, so one run gives it one part at most.


def ipp_attribute(tag, name, value):
    if isinstance(value, int):
        value = struct.pack(">i", value)
    elif isinstance(value, str):
        value = value.encode("utf-8")
    name = name.encode("ascii")
    return bytes([tag]) + struct.pack(">H", len(name)) + name + struct.pack(">H", len(value)) + value


def ipp_parse(data):
    """The status and the attributes (name to list of raw values) of a reply."""
    if len(data) < 9:
        raise PartError("the printer gave no IPP reply")
    status, attributes, name, at = struct.unpack(">H", data[2:4])[0], {}, None, 8
    while at < len(data) and data[at] != 3:
        if data[at] < 0x10:
            at, name = at + 1, None
            continue
        parts = []
        at += 1
        for _ in range(2):
            size = int.from_bytes(data[at:at + 2], "big")
            parts.append(data[at + 2:at + 2 + size])
            at += 2 + size
        name = parts[0].decode("ascii", "replace") or name
        attributes.setdefault(name, []).append(parts[1])
    return status, attributes


class Printer:
    def __init__(self, address):
        url = urllib.parse.urlsplit(address.strip())
        try:
            port = url.port or 631
        except ValueError:
            port = 0
        host = url.hostname or ""
        try:
            here = ipaddress.ip_address(host).is_loopback
        except ValueError:
            here = False
        if not host or not port or url.scheme not in ("ipps", "ipp"):
            raise PartError("the address of a printer looks like ipps://printer.local:631/ipp/print")
        if url.scheme == "ipp" and not here:
            raise PartError("ipp:// sends the page unencrypted: this printer needs an ipps:// address")
        if re.match(r"^/(printers|classes|jobs|admin)(/|$)", url.path):
            raise PartError("this is the print queue of a computer: it keeps a copy on its disk")
        self.secure, self.host, self.port, self.path = url.scheme == "ipps", host, port, url.path or "/"
        self.uri = address.strip()

    def call(self, operation, operation_attributes=(), job_attributes=(), document=b""):
        body = b"\x02\x00" + struct.pack(">HI", operation, 1) + b"\x01"
        body += ipp_attribute(0x47, "attributes-charset", "utf-8") + ipp_attribute(0x48, "attributes-natural-language", "en")
        body += ipp_attribute(0x45, "printer-uri", self.uri)
        body += b"".join(ipp_attribute(*a) for a in operation_attributes)
        if job_attributes:
            body += b"\x02" + b"".join(ipp_attribute(*a) for a in job_attributes)
        body += b"\x03" + document
        if self.secure:
            context = ssl.create_default_context()  # printers have certificates of their own making
            context.check_hostname = False
            context.verify_mode = ssl.CERT_NONE
            connection = http.client.HTTPSConnection(self.host, self.port, timeout=60, context=context)
        else:
            connection = http.client.HTTPConnection(self.host, self.port, timeout=60)
        try:
            connection.request("POST", self.path, body, {"Content-Type": "application/ipp"})
            reply = connection.getresponse()
            data = reply.read(1 << 20)
        except (OSError, http.client.HTTPException):
            raise PartError("the printer cannot be reached: is it on, and in the same network?") from None
        finally:
            connection.close()
        if reply.status != 200:
            raise PartError("the printer refused the call (HTTP %d)" % reply.status)
        return ipp_parse(data)

    def print_page(self, pdf, sending=lambda: None, wait=120):
        """Prints one page and waits for the end of the job; a job that does not end is cancelled. `sending` is called just before the page leaves."""
        status, about = self.call(0x000B)
        formats = about.get("document-format-supported", [])
        if status >= 0x0400:
            raise PartError("the printer does not tell what it can print (%04x)" % status)
        if b"application/pdf" in formats:
            kind, document = "application/pdf", pdf
        elif b"image/jpeg" in formats:
            code, document = helper("page", pdf)
            if code or not document:
                raise PartError("the page could not be made as a picture for this printer")
            kind = "image/jpeg"
        else:
            raise PartError("this printer takes neither PDF nor JPEG")
        owner = (0x42, "requesting-user-name", "owner")
        sending()
        status, job = self.call(
            0x0002,
            [owner, (0x42, "job-name", "page"), (0x49, "document-format", kind)],
            [(0x21, "copies", 1), (0x44, "sides", "one-sided"), (0x44, "print-scaling", "fit")],
            document,
        )
        if status >= 0x0400 or not job.get("job-id"):
            raise PartError("the printer refused the page (%04x)" % status)
        number, end = (0x21, "job-id", int.from_bytes(job["job-id"][0], "big")), time.monotonic() + wait
        try:
            while time.monotonic() < end:
                time.sleep(1)
                status, job = self.call(0x0009, [number])
                state = int.from_bytes((job.get("job-state") or [b"\x09"])[0], "big")
                if status >= 0x0400 or state == 9:
                    return
                if state in (7, 8):
                    raise PartError("the printer gave the page up")
            raise PartError("the printer did not print within %d seconds: look at its display" % wait)
        except BaseException:
            with contextlib.suppress(PartError):
                self.call(0x0008, [number, owner])  # Cancel-Job: the page must not come out later
            raise


def find_printers():
    _, found = try_run([IPPFIND, "-T", "6", "_ipps._tcp", "--print"], timeout=30)
    addresses = []
    for line in found.decode("utf-8", "replace").splitlines():
        try:
            Printer(line)
        except PartError:
            continue
        addresses.append(line.strip())
    return sorted(set(addresses))[:9]


# --- USB sticks -----------------------------------------------------------------------------------------------------


def volumes():
    return sorted(os.path.join("/Volumes", name) for name in os.listdir("/Volumes") if not name.startswith("."))


def volume_facts(folder):
    code, out = try_run([DISKUTIL, "info", "-plist", folder])
    try:
        return plistlib.loads(out) if code == 0 else {}
    except Exception:
        return {}


def eject(disk):
    return try_run([DISKUTIL, "eject", disk])[0] == 0


def part_files(folder):
    """The part files on a volume, in any folder of it."""

    def refused(error):
        if error.filename == folder and not isinstance(error, PermissionError):
            raise PartError("the stick cannot be read: %s" % error.strerror)
        if error.filename == folder:
            raise PartError("macOS does not let Terminal read the stick: System Settings, Privacy & Security, Files and Folders, Terminal, Removable Volumes")

    found, seen = [], 0
    for where, _, names in os.walk(folder, onerror=refused):
        found += [os.path.join(where, name) for name in names if name.endswith(STICK_SUFFIX) and not name.startswith("._")]
        seen += len(names) + 1
        if seen > 50000:
            raise PartError("this stick holds very many files: take an empty one")
    return found


def stick_problem(folder, facts):
    """Why this folder is not a USB stick for one part, or None."""
    if facts.get("MountPoint") != folder or os.path.realpath(folder) != folder:
        return "%s is not the top folder of a stick" % folder
    if facts.get("Internal") is not False or facts.get("BusProtocol") not in ("USB", "Secure Digital"):
        return "%s is not a USB stick or a memory card" % folder
    if facts.get("FilesystemType") not in ("msdos", "exfat", "hfs"):
        return "%s has a file system for system or backup disks: take a stick with exFAT or FAT" % folder
    if os.path.exists(os.path.join(folder, "Backups.backupdb")):
        return "%s is a Time Machine disk" % folder
    if not facts.get("WritableVolume"):
        return "%s is write-protected" % folder
    return None


def write_to_stick(folder, part, date, sending=lambda: None):
    """Writes the part to a stick that holds no other part, reads it back and ejects the stick. True when it was ejected."""
    about = volume_facts(folder)
    problem = stick_problem(folder, about)
    if problem:
        raise PartError(problem)
    if part_files(folder):
        raise PartError("a part is on this stick already: every part needs its own stick")
    path = os.path.join(folder, "azlin-release-key-part-%d%s" % (part.number, STICK_SUFFIX))
    page = page_text(part, date).encode("ascii")
    sending()
    try:
        file = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        try:
            os.write(file, page)
            os.fsync(file)
            if sys.platform == "darwin":
                fcntl.fcntl(file, 51)  # F_FULLFSYNC: out of the cache of the stick
        finally:
            os.close(file)
        file = os.open(path, os.O_RDONLY)
        try:
            if sys.platform == "darwin":
                fcntl.fcntl(file, 48, 1)  # F_NOCACHE: from the stick, not from memory
            back = os.read(file, MOST_FILE_BYTES)
        finally:
            os.close(file)
        if back != page:
            raise OSError(0, "it gave back something else than was written")
    except OSError as error:
        with contextlib.suppress(OSError):
            os.unlink(path)
        raise PartError("the stick did not take the part (%s): take another stick and destroy this one" % error.strerror) from None
    return eject(about.get("ParentWholeDisk") or folder)


def read_from_stick(folder):
    found = part_files(folder)
    if len(found) != 1:
        raise PartError("%s holds %s part files" % (folder, len(found) or "no"))
    with open(found[0], "rb") as file:
        return part_from_page(file.read(MOST_FILE_BYTES).decode("ascii", "replace"))


# --- the proof: sign a random text and verify it with the public key ------------------------------------------------


class RamDisk:
    """A small disk in memory; its folder is the value of `with`. `left` is its name when it could not be ejected."""

    left = None

    def __enter__(self):
        code, out = run([HDIUTIL, "attach", "-nomount", "ram://8192"])
        self.device = out.decode("ascii", "replace").strip()
        if code or not re.match(r"^/dev/disk[0-9]+$", self.device):
            raise Stop("the RAM disk could not be made")
        name = "AZKEY" + os.urandom(4).hex().upper()
        self.folder = "/Volumes/" + name
        try:
            code, _ = run([DISKUTIL, "erasevolume", "HFS+", name, self.device])
            if code or not os.path.ismount(self.folder):
                raise Stop("the RAM disk could not be opened")
            os.chmod(self.folder, 0o700)
            open(os.path.join(self.folder, ".metadata_never_index"), "wb").close()
        except BaseException:
            self.__exit__()
            raise
        return self.folder

    def __exit__(self, *_):
        with undisturbed():
            for _ in range(5):
                if try_run([HDIUTIL, "detach", "-force", self.device])[0] == 0:
                    return
                time.sleep(1)
            self.left = os.path.basename(self.folder)


def find_programs(folder, names):
    """The paths of programs of libs/crypto. The ones that are taken by default must be the known programs, before one is started."""
    pair = [os.path.join(os.path.abspath(folder or SIGNER_FOLDER), name) for name in names]
    if not all(os.access(path, os.X_OK) for path in pair):
        raise Stop(
            "%s missing in %s. Build them in the Azlin source code (github.com/fschutt/azul):\n"
            "  cargo build --release --locked -p azlin-crypto --features os-rng --example azlin_sign --example azlin_verify --example azlin_keybox\n"
            "and start again with --bin and the full path of the folder target/release/examples"
            % (" and ".join(names) + (" are" if len(names) > 1 else " is"), os.path.dirname(pair[0]))
        )
    if not folder:
        for path in pair:
            with open(path, "rb") as file:
                if hashlib.sha256(file.read()).hexdigest() != SIGNER_SHA256.get(os.path.basename(path)):
                    raise Stop("%s is not the program this tool knows. It was not started." % path)
    return pair


def find_signer(folder):
    return find_programs(folder, ("azlin_sign", "azlin_verify"))


def public_key(path):
    try:
        with open(path, "r", encoding="ascii") as file:
            text = file.read(MOST_FILE_BYTES).strip()
    except (OSError, ValueError):
        raise Stop("the public key %s cannot be read" % path) from None
    if not re.match(r"^[0-9a-f]{5248}$", text):
        raise Stop("%s is not a public key of suite 3" % path)
    return text


def prove(secret, options):
    """Whether a signature made with `secret` verifies with the public key. A program that fails is a Stop: it says nothing about the secret."""
    signer, verifier = find_signer(options.bin)
    public = public_key(options.public)
    disk = RamDisk()
    try:
        code, said = signed_and_verified(disk, secret, signer, verifier, public)
    finally:
        if disk.left:
            options.after.append("Eject the RAM disk %s in the Finder. The key is not on it any more." % disk.left)
    if code == 1:
        return False
    if code or said.decode("ascii", "replace").strip() != "verified: suite 3, key " + options.key_id:
        raise Stop("azlin_verify did not work (status %d), or %s is not the key %s. Keep the parts." % (code, options.public, options.key_id))
    return True


def signed_and_verified(disk, secret, signer, verifier, public):
    """Status and output of azlin_verify for a random text signed with `secret`."""
    with disk as folder:
        key, text, signature = (os.path.join(folder, name) for name in ("secret.key", "text", "text.sig"))
        with open(text, "wb") as file:
            file.write(os.urandom(32).hex().encode("ascii"))
        file = os.open(key, os.O_RDWR | os.O_CREAT | os.O_EXCL, 0o600)
        try:
            os.unlink(key)  # before the key is in it: the file has no name while it holds the key
            os.write(file, secret)
            os.lseek(file, 0, os.SEEK_SET)
            code, _ = run([signer, "sign", "/dev/fd/%d" % file, text, signature], keep=(file,))
        finally:
            os.lseek(file, 0, os.SEEK_SET)
            os.write(file, bytes(len(secret)))
            os.close(file)
        if code:
            raise Stop("azlin_sign did not work (status %d). This says nothing about the key or the parts: keep them." % code)
        return run([verifier, public, text, signature])


# --- the keychain ---------------------------------------------------------------------------------------------------
# These functions are the only ones that touch it. Only the owner runs them; the tests put files in their place.


def keychain_has(name):
    """Whether the item is there; its content is not read. Only status 44 (errSecItemNotFound) means that it is not."""
    code, _ = run([SECURITY, "find-generic-password", "-a", ACCOUNT, "-s", name], timeout=300)
    if code not in (0, 44):
        raise Stop("the keychain did not answer (status %d). Did macOS ask for a password? Then start again and enter the login password of this Mac." % code)
    return code == 0


def keychain_get(name):
    """The content of an item, or None."""
    code, out = run([SECURITY, "find-generic-password", "-a", ACCOUNT, "-s", name, "-w"], timeout=300)
    return None if code else out.strip()


def keychain_add(name, value):
    """A new item; an item that is there stays as it is. `-T ""`: it trusts no program, so macOS asks for the login password each time it is read.
    Without that word it trusts `security`, which made it, and any program of this account can start `security` and get the key without a question.
    The value goes in on the standard input: the arguments of a program are public."""
    run([SECURITY, "-i"], b'add-generic-password -a "%s" -s "%s" -T "" -w "%s"\n' % (ACCOUNT.encode("ascii"), name.encode("ascii"), value), timeout=300)


def keychain_add_android(text):
    """The item of the Android key, byte for byte as release_sign.py makes it: it trusts no program, so macOS asks each time it is read."""
    line = b'add-generic-password -a %s -s %s -T "" -w %s\n' % (ACCOUNT.encode("ascii"), ANDROID_SERVICE.encode("ascii"), text)
    if len(line) > 4000:  # the longest line that `security -i` takes
        raise Stop("the Android key is too long for one entry of the keychain")
    run([SECURITY, "-i"], line, timeout=300)


def keychain_delete(name):
    run([SECURITY, "delete-generic-password", "-a", ACCOUNT, "-s", name], timeout=300)


REPLACE = (
    "To put a good key there: prove two parts with release_key_check.sh. Then delete the entries %s and %s-part1 "
    "in the app Keychain Access (Schlüsselbundverwaltung) and start release_key_restore.sh." % (SERVICE, SERVICE)
)


def keychain_read():
    """The secret: an index item `parts-N_digits-D_sha256-H` and the hex digits in the items SERVICE-part1 to N."""
    index = re.match(rb"^parts-([1-9])_digits-([0-9]{1,5})_sha256-([0-9a-f]{64})$", keychain_get(SERVICE) or b"")
    if not index:
        raise Stop("the keychain did not give the release key. Did macOS ask for a password? Then start again and enter the login password of this Mac.")
    digits = b"".join(keychain_get("%s-part%d" % (SERVICE, n)) or b"" for n in range(1, int(index.group(1)) + 1))
    right = hmac.compare_digest(hashlib.sha256(digits).hexdigest().encode("ascii"), index.group(3))
    if not right or len(digits) != 2 * SECRET_BYTES or int(index.group(2)) != len(digits):
        raise Stop("the key in the keychain is damaged or was not given out completely. Nothing was made. " + REPLACE)
    return bytearray.fromhex(digits.decode("ascii"))


def keychain_store(secret):
    """Stores the secret in the form that release_sign.sh reads, and reads it back. All of it or nothing."""
    digits = secret.hex().encode("ascii")
    index = b"parts-1_digits-%d_sha256-%s" % (len(digits), hashlib.sha256(digits).hexdigest().encode("ascii"))
    items = ((SERVICE + "-part1", digits), (SERVICE, index))
    asked = []
    with undisturbed():
        try:
            for name, value in items:
                if keychain_has(name):
                    raise Stop("the entry %s is there already" % name)
                asked.append((name, value))
                keychain_add(name, value)
                if not hmac.compare_digest(keychain_get(name) or b"", value):
                    raise Stop("the entry %s did not take its content" % name)
        except BaseException:
            try:
                for name, value in asked:
                    if keychain_get(name) == value:  # only what this run wrote
                        keychain_delete(name)
                left = [name for name, _ in asked if keychain_has(name)]
            except Stop:
                left = [name for name, _ in asked]
            if left:
                raise Stop("the keychain did not take the key, and the entry %s may be in it. %s" % (left[0], REPLACE)) from None
            raise Stop("the keychain did not take the key. Nothing of it was stored. Start the restore again.") from None


# --- the backup of the Android key --------------------------------------------------------------------------------

BACKUP_LINES = re.compile(
    rb"\A(azlin-android-key-backup 1\n"
    rb"# [^\n]{1,200}\n"
    rb"release-key ([0-9a-f]{32})\n"
    rb"set ([0-9A-F]{8})\n"
    rb"made [0-9]{4}-[0-9]{2}-[0-9]{2}\n"
    rb"certificate-sha256 ([0-9a-f]{64})\n"
    rb"certificate ([A-Za-z0-9+/]{200,3400}={0,2})\n)"
    rb"sealed ([A-Za-z0-9+/]{200,8000}={0,2})\n\Z"
)


def unbase64(text, what):
    with contextlib.suppress(binascii.Error, ValueError):
        data = base64.b64decode(text, validate=True)
        if base64.b64encode(data) == bytes(text):  # the one spelling: a changed last character is damage too
            return data
    raise Stop("%s is damaged" % what)


def armored(der, name):
    return b"-----BEGIN %s-----\n%s-----END %s-----\n" % (name, base64.encodebytes(der), name)


def unarmored(pem, name, what):
    found = re.findall(rb"-----BEGIN %s-----([A-Za-z0-9+/=\s]+)-----END %s-----" % (name, name), pem)
    if len(found) != 1:
        raise Stop("%s is not one %s" % (what, name.decode("ascii").lower()))
    return unbase64(b"".join(found[0].split()), what)


def key_of_certificate(der):
    """The public key in a certificate."""
    code, pem = run([OPENSSL, "x509", "-noout", "-pubkey"], armored(der, b"CERTIFICATE"))
    if code:
        raise Stop("openssl does not read the Android certificate")
    return unarmored(pem, b"PUBLIC KEY", "the key of the certificate")


def android_key_fits(text, certificate, place):
    """Whether the text of a keychain item is the key of the certificate: the same public key, and a signature that verifies with it."""
    pem = armored(unbase64(text, place), b"PRIVATE KEY")
    code, public = run([OPENSSL, "pkey", "-pubout"], pem)
    if code:
        raise Stop("%s is damaged: openssl does not read it" % place)
    if unarmored(public, b"PUBLIC KEY", place) != key_of_certificate(certificate):
        return False
    words = os.urandom(32)
    if b"RSA key ok" not in run([OPENSSL, "rsa", "-check", "-noout"], pem)[1]:
        raise Stop("%s is damaged: its numbers do not fit together" % place)
    with piped(pem) as (key,):
        code, signature = run([OPENSSL, "dgst", "-sha512", "-sign", "/dev/fd/%d" % key], words, keep=(key,))
    if not code:
        with piped(public, signature) as (key, signed):
            code, _ = run([OPENSSL, "dgst", "-sha512", "-verify", "/dev/fd/%d" % key, "-signature", "/dev/fd/%d" % signed], words, keep=(key, signed))
    if code:
        raise Stop("%s is damaged: it does not sign" % place)
    return True


@contextlib.contextmanager
def piped(*texts):
    """Open files with these contents, a few kilobytes each, for the /dev/fd arguments of a program."""
    readers = []
    try:
        for text in texts:
            reader, writer = os.pipe()  # holds 16 KiB at least
            readers.append(reader)
            os.write(writer, text)
            os.close(writer)
        yield readers
    finally:
        for reader in readers:
            os.close(reader)


def read_file(path, what, most=MOST_FILE_BYTES):
    try:
        with open(path, "rb") as file:
            data = file.read(most + 1)
    except OSError as error:
        raise Stop("%s %s cannot be read: %s" % (what, path, error.strerror)) from None
    if len(data) > most:
        raise Stop("%s %s is too long" % (what, path))
    return data


def certificate_path(options):
    """The certificate named with --certificate, else the first one that is there, else the place where it belongs."""
    if options.certificate:
        return options.certificate
    there = [path for path in CERTIFICATES if os.path.exists(path)] or [path for path in CERTIFICATES if os.path.isdir(os.path.dirname(path))]
    return os.path.normpath(there[0]) if there else None


def check_certificate(der, options):
    """Android compares the certificate: this one is the one that release_cert.sha256 names, and every certificate that lies in the usual
    places or was named. Returns whether there is a release_cert.sha256."""
    places, pinned = CERTIFICATES + ((options.certificate,) if options.certificate else ()), False
    for path in places:
        if os.path.exists(path) and unarmored(read_file(path, "the certificate"), b"CERTIFICATE", path) != der:
            raise Stop("%s is another certificate. Nothing was changed: installed apps take updates from one certificate only" % os.path.normpath(path))
        pin = os.path.join(os.path.dirname(os.path.abspath(path)), "release_cert.sha256")
        if os.path.exists(pin):
            pinned = True
            named = re.findall(rb"(?<![0-9a-f])[0-9a-f]{64}(?![0-9a-f])", read_file(pin, "the file").lower().replace(b":", b""))
            if named != [hashlib.sha256(der).hexdigest().encode("ascii")]:
                raise Stop("%s names another certificate. Nothing was changed: installed apps take updates from that one only" % os.path.normpath(pin))
    return pinned


class Backup:
    """What a backup file says without being opened, and the sealed key."""

    def __init__(self, data, path):
        found = BACKUP_LINES.match(data)
        if not found:
            raise Stop("%s is no backup of the Android key, or it is damaged" % path)
        self.context, self.box = found.group(1), unbase64(found.group(6), path)
        self.release_key, self.set_name = found.group(2).decode("ascii"), found.group(3).decode("ascii")
        self.certificate = unbase64(found.group(5), path)
        if hashlib.sha256(self.certificate).hexdigest().encode("ascii") != found.group(4):
            raise Stop("the certificate in %s is damaged" % path)
        self.path = path

    def check_release_key(self, options, what_now):
        if self.release_key != options.key_id:
            raise Stop("%s was made with the parts of the release key %s, the release key is %s. %s" % (self.path, self.release_key, options.key_id, what_now))

    def open(self, secret, options):
        """The text of the keychain item, after the check that it is the key of the certificate."""
        code, text = keybox("open", secret, self.context, self.box, options)
        if code == 1:
            raise Stop("the backup does not open with these parts, or it was changed")
        if not android_key_fits(text, self.certificate, "the key in " + self.path):
            raise Stop("the key in %s is not the key of its certificate" % self.path)
        return text


def keybox(mode, secret, context, data, options):
    """azlin_keybox: status 0 and the answer, or status 1 when a box does not open. Every other status is a Stop."""
    program = find_programs(options.bin, ("azlin_keybox",))[0]
    code, out = run([program, mode], bytes(secret) + len(context).to_bytes(2, "big") + context + data)
    if code > 1 or code < 0 or (mode == "seal" and code) or (not code and not out):
        raise Stop("azlin_keybox did not work (status %d). This says nothing about the key or the parts: keep them." % code)
    return code, out


def backup_page(secret, text, certificate, set_name, options):
    """The content of a backup file."""
    context = b"azlin-android-key-backup 1\n# Two parts of the release key open it: release_key_android.sh restore FILE, github.com/fschutt/azul scripts/release_custody\n"
    context += b"release-key %s\nset %s\nmade %s\n" % (options.key_id.encode("ascii"), set_name.encode("ascii"), datetime.date.today().isoformat().encode("ascii"))
    context += b"certificate-sha256 %s\ncertificate %s\n" % (hashlib.sha256(certificate).hexdigest().encode("ascii"), base64.b64encode(certificate))
    return context + b"sealed " + base64.b64encode(keybox("seal", secret, context, text, options)[1]) + b"\n"


# --- the terminal ---------------------------------------------------------------------------------------------------


class Screen:
    """The second screen of the terminal: nothing on it reaches the scrollback, and it is cleared at the end."""

    WIDTH, HEIGHT = 80, 24

    def __enter__(self):
        self.tty = os.open("/dev/tty", os.O_RDWR | os.O_NOCTTY)
        size = os.get_terminal_size(self.tty)
        if size.columns < self.WIDTH or size.lines < self.HEIGHT:
            os.close(self.tty)
            raise Stop("make the window larger: at least %d columns and %d rows" % (self.WIDTH, self.HEIGHT))
        self.saved = termios.tcgetattr(self.tty)
        tty.setcbreak(self.tty)
        mode = termios.tcgetattr(self.tty)
        for key in (termios.VQUIT, termios.VSUSP):  # Ctrl-\ and Ctrl-Z are keys like any other here
            mode[6][key] = bytes([os.fpathconf(self.tty, "PC_VDISABLE") & 0xFF])
        termios.tcsetattr(self.tty, termios.TCSAFLUSH, mode)
        with contextlib.suppress(OSError):  # the Mac and its display stay awake as long as this process lives
            subprocess.Popen([CAFFEINATE, "-di", "-w", str(os.getpid())], stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.send("\x1b[?1049h\x1b[2J\x1b[H")
        return self

    def __exit__(self, *_):
        with undisturbed(), contextlib.suppress(OSError, termios.error):  # the window may be gone
            self.send("\x1b[2J\x1b[H\x1b[?1049l")
            termios.tcsetattr(self.tty, termios.TCSAFLUSH, self.saved)
            os.close(self.tty)

    def send(self, text):
        data = text.encode("utf-8")
        while data:
            data = data[os.write(self.tty, data):]

    def show(self, rows):
        """A new page, long rows wrapped; every row is placed, so that the screen never scrolls. Returns the number of the row below."""
        lines = []
        for row in rows:
            indent = " " * (len(row) - len(row.lstrip()))
            lines += textwrap.wrap(row, self.WIDTH - 1, subsequent_indent=indent) if len(row) >= self.WIDTH else [row]
        while lines and not lines[-1]:
            lines.pop()
        self.send("\x1b[2J" + "".join("\x1b[%d;1H%s" % (n, line) for n, line in enumerate(lines[: self.HEIGHT], 1)))
        return min(len(lines) + 2, self.HEIGHT)

    def key(self):
        """One typed character; the arrow keys and the like are dropped. Ends the program after a sleep of the Mac or a long pause."""
        while True:
            running, clock = time.monotonic(), time.time()
            while not select.select([self.tty], [], [], 1)[0]:
                waited = time.monotonic() - running  # stands still while the Mac sleeps
                if time.time() - clock - waited > 30:
                    raise Stop("the Mac was asleep: the screen was cleared")
                if waited > IDLE_SECONDS:
                    raise Stop("no key for %d minutes: the screen was cleared" % (IDLE_SECONDS // 60))
            try:
                byte = os.read(self.tty, 1)
            except OSError:
                byte = b""
            if not byte:
                raise Stop("the window was closed")
            if byte == b"\x1b":
                while select.select([self.tty], [], [], 0.05)[0]:
                    if os.read(self.tty, 1).isalpha():
                        break
                continue
            if byte < b"\x80":
                return byte.decode("ascii")

    def ask(self, row, question, groups=False):
        """A typed line, shown while it is typed (in groups of four for a part)."""
        typed = ""
        while True:
            shown = in_fours(typed) if groups else typed
            self.send("\x1b[%d;1H\x1b[K%s%s" % (row, question, shown[-(self.WIDTH - len(question) - 1):]))
            key = self.key()
            if key in "\r\n":
                return typed.strip()
            if key in "\x7f\x08":
                typed = (typed.rstrip() if groups else typed)[:-1]
            elif key == "\x15":
                typed = ""
            elif key.isprintable() and len(typed) < 300:
                typed += key

    def choose(self, row, question, choices):
        while True:
            answer = self.ask(row, question).lower()
            if answer in choices:
                return answer


def in_fours(typed):
    pure = typed.replace(" ", "").upper()
    return " ".join(pure[i:i + 4] for i in range(0, len(pure), 4))


# --- reading parts ----------------------------------------------------------------------------------------------------


def ask_typed(screen, title, right=None):
    """The part from the keyboard. With `right`, the part that the sheet must hold, a wrong line is shown as it has to be."""
    data, notes = "", []
    while len(data) < LINE_DATA * LINES:
        number = len(data) // LINE_DATA + 1
        head = [title, "", "Type the 9 lines from the sheet. Small letters are fine. b goes back.", ""]
        screen.show(head + ["%d  right" % n for n in range(1, number)] + [""] * (LINES - number + 2) + notes)
        typed = screen.ask(len(head) + number, "%d  " % number, groups=True)
        notes = []
        if typed.lower() == "b":
            raise Back
        try:
            if typed.upper().startswith(QR_PREFIX):  # a hand scanner types the whole QR code
                return part_from_qr(typed)
            if typed:
                line = line_data(number, typed, data)
                if right and not right.text().startswith(data + line):
                    raise PartError("line %d is of another sheet" % number)
                data += line
        except PartError as error:
            notes = ["You typed:      " + in_fours(typed)[:60]]
            if right:
                row = screen.show([title, "", "Line %d is not right." % number, ""] + notes + ["It has to be:   " + in_fours(right.lines()[number - 1]), "", "Compare it with the sheet and correct the sheet. Then type the line from the sheet again."])
                screen.ask(row, "Enter when the sheet is right: ")
                notes = []
            else:
                notes += [str(error)[0].upper() + str(error)[1:]]
    return part_from_text(data)


def ask_camera(screen, title, right=None):
    screen.show([title, "", "A camera window opens in a few seconds. Hold the QR code of the page into the picture.", "", "Closing the window stops it."])
    code, out = helper("scan")
    if code:
        raise PartError("the camera read no QR code of a part")
    return part_from_qr(out.decode("ascii", "replace"))


def ask_stick(screen, title, right=None):
    while True:
        there = [folder for folder in volumes() if os.path.ismount(folder)][:9]
        rows = [title, "", "Put in the stick with the part."] + ["  %d  %s" % (n, os.path.basename(v)) for n, v in enumerate(there, 1)]
        answer = screen.ask(screen.show(rows), "Number of the stick, Enter to look again, b to go back: ").lower()
        if answer == "b":
            raise Back
        if answer.isdigit() and 1 <= int(answer) <= len(there):
            return read_from_stick(there[int(answer) - 1])


READERS = {"1": ask_typed, "2": ask_camera, "3": ask_stick}


def ask_part(screen, others, key_id, title, optional=False, set_name=None):
    """Asks until a part is right and fits to `others`. None when it is optional and Enter came."""
    note = ""
    while True:
        row = screen.show([title, "", "  1  type it", "  2  hold the QR code of a printed page into the camera", "  3  read it from a USB stick", "", note])
        end = ", or Enter to end: " if optional else ": "
        answer = screen.choose(row, "1, 2 or 3" + end, ("1", "2", "3", "") if optional else ("1", "2", "3"))
        if not answer:
            return None
        note = ""
        try:
            part = READERS[answer](screen, title)
            check_member(part, others, key_id, set_name)
            return part
        except PartError as error:
            note = "Not taken: %s." % error
        except Back:
            pass


def ask_pair(screen, options, of="", set_name=None):
    first = ask_part(screen, [], options.key_id, "FIRST PART" + of, set_name=set_name)
    second = ask_part(screen, [first], options.key_id, "SECOND PART (part %d is read)" % first.number)
    screen.show(["Parts %d and %d are read. Making a signature to prove the key ..." % (first.number, second.number)])
    secret = join_shares(first.number, first.share, second.number, second.share)
    if not prove(secret, options):
        wipe(secret)
        raise Stop("the two parts are intact, but they do not give the %s %s" % (KEY_NAME, options.key_id))
    return first, second, secret


# --- giving parts out -------------------------------------------------------------------------------------------------


class Given:
    """What left the program in this run."""

    def __init__(self):
        self.out = set()  # the parts of which a sheet, page or file may exist
        self.tries = 0  # copies begun
        self.loose = set()  # the parts of which a copy was begun and not read back
        self.printed = None  # the part that went to a printer
        self.stick_only = None  # the part that is on no paper

    def begin(self, part):
        self.out.add(part.number)
        self.tries += 1


def read_back(screen, part, title, ways):
    """Reads the part from what the owner made of it; only then it counts."""
    note = ""
    while True:
        answer = ways[0]
        if len(ways) > 1:
            row = screen.show([title, "", "  1  type it", "  2  hold the QR code into the camera", "", note])
            answer = screen.choose(row, "1 or 2, b to go back: ", ways + ("b",))
        if answer == "b":
            raise Back
        try:
            back = READERS[answer](screen, title, part)
            if back.text() == part.text():
                return
            note = "Not taken: this is not the part that was just made."
        except PartError as error:
            note = "Not taken: %s." % error


def give_by_hand(screen, part, date, given):
    given.begin(part)
    rows = ["Take a new sheet of paper and write down all of this:", ""]
    rows += ["  Azlin %s, part %d of %d, set %s, %s" % (KEY_NAME, part.number, PARTS, part.set_name(), date)]
    rows += ["  Any 2 of 3 parts restore it: github.com/fschutt/azul scripts/release_custody"]
    rows += ["  Belongs to: (your name and phone, and who knows where the other parts are)", ""]
    rows += ["  %d   %s" % (n, grouped(line)) for n, line in enumerate(part.lines(), 1)]
    rows += ["", "The letters I, L, O and U do not occur: 0 is zero, 1 is one.", "No photo: a phone sends photos to the cloud."]
    screen.ask(screen.show(rows), "Enter when it is written, then you type it back: ")
    read_back(screen, part, "PART %d: TYPE IT BACK FROM YOUR SHEET" % part.number, ("1",))


def give_to_printer(screen, part, date, given, address=None):
    if given.printed not in (None, part.number):
        raise PartError("part %d went to a printer, and a printer gets one part only. Write this one by hand or take a stick" % given.printed)
    if not address:
        screen.show(["Looking for printers in this network ..."])
        found = find_printers()
        rows = ["The page goes straight to the printer; the print queue of the Mac gets no copy.", ""]
        rows += ["  %d  %s" % (n, uri) for n, uri in enumerate(found, 1)] or ["  No printer found that takes encrypted pages (ipps). Go back and write it by hand."]
        answer = screen.ask(screen.show(rows), "Number or address (ipps://...), Enter to go back: ")
        if not answer:
            raise Back
        if answer.isdigit() and not 1 <= int(answer) <= len(found):
            raise PartError("there is no printer %s" % answer)
        address = found[int(answer) - 1] if answer.isdigit() else answer
    printer = Printer(address)
    screen.show(["Part %d goes to %s ..." % (part.number, printer.host)])

    def sending():
        given.begin(part)
        given.printed = part.number

    try:
        printer.print_page(page_pdf(part, date), sending)
    except PartError as error:
        raise PartError("%s%s" % (error, ". If the page still comes out, destroy it" if given.printed else "")) from None
    title = "PART %d: READ IT BACK FROM THE PAGE" % part.number
    row = screen.show(["Take the page out of the printer now."])
    if screen.choose(row, "Is it complete and easy to read? y or n: ", ("y", "n")) == "n":
        raise PartError("destroy this page")
    read_back(screen, part, title, ("1", "2"))


def give_to_stick(screen, part, date, given):
    while True:
        good, bad = {}, []
        for folder in volumes():
            facts = volume_facts(folder)
            problem = stick_problem(folder, facts)
            if not problem:
                good[str(len(good) + 1)] = folder
            elif facts.get("Internal") is False:
                bad.append("  not taken: " + problem)
        rows = ["Put in an empty USB stick, one that holds no other part.", ""]
        rows += ["  %s  %s" % (n, os.path.basename(folder)) for n, folder in list(good.items())[:9]] or ["  no stick found"]
        answer = screen.ask(screen.show(rows + [""] + bad[:3]), "Number or name, Enter to look again, b to go back: ")
        if answer.lower() == "b":
            raise Back
        good.update({os.path.basename(folder): folder for folder in good.values()})
        if answer.replace("/Volumes/", "", 1) in good:
            folder = good[answer.replace("/Volumes/", "", 1)]
            break
    screen.show(["Writing part %d to %s ..." % (part.number, os.path.basename(folder))])
    ejected = write_to_stick(folder, part, date, lambda: given.begin(part))
    row = screen.show(["Part %d is on the stick and was read back." % part.number, "", "Take the stick out%s and label it: part %d." % ("" if ejected else " (eject it in the Finder first)", part.number)])
    screen.ask(row, "Enter when it is out: ")


def give_part(screen, part, date, given, address):
    """Offers the ways to give the part out until it was read back from one medium or more. One part in a run may be on a stick only."""
    note, done, paper = "", False, False
    while True:
        rows = ["PART %d OF %d" % (part.number, PARTS), "", "  1  write it down by hand", "  2  print it (one part in a run)", "  3  put it on a USB stick", "", note]
        row = screen.show(rows)
        last = "n to finish" if part.number == PARTS else "n for the next part"
        question = "%s, or 1, 2 or 3 for one more copy of part %d: " % (last, part.number) if done else "1, 2 or 3: "
        answer = screen.choose(row, question, ("1", "2", "3", "n") if done else ("1", "2", "3"))
        if answer == "n" and not paper and given.stick_only:
            note = "Parts %d and %d would both be on sticks only, and sticks can be empty after some years. Put this one on paper too." % (given.stick_only, part.number)
            continue
        if answer == "n":
            given.stick_only = given.stick_only if paper else part.number
            return
        note, tries = "", given.tries
        try:
            if answer == "1":
                give_by_hand(screen, part, date, given)
            elif answer == "2":
                give_to_printer(screen, part, date, given, address)
            else:
                give_to_stick(screen, part, date, given)
            done, paper = True, paper or answer != "3"
            note = "Part %d is read back and right. Put it into envelope %d." % (part.number, part.number)
            continue
        except PartError as error:
            note = "Not done: %s." % error
        except Back:
            if given.tries > tries:
                note = "This copy of part %d does not count: it was not read back. DESTROY IT, or choose 1 and go on with the same sheet." % part.number
        if given.tries > tries:
            given.loose.add(part.number)


# --- the commands -----------------------------------------------------------------------------------------------------

KEYCHAIN_QUESTION = "macOS may ask for the password of the keychain, once for each entry: it is your login password of this Mac. Choose Allow, not Always Allow."
ANDROID_QUESTION = "macOS asks for the Android key now: enter the login password of this Mac and click Allow, never Always Allow."


def own_command(name):
    return "bash %s" % os.path.join(HERE, name)


def file_vault_is_off():
    return b"FileVault is Off" in try_run([FDESETUP, "status"])[1]


def command_split(options):
    find_signer(options.bin)
    public_key(options.public)
    given, finished = Given(), False
    try:
        with Screen() as screen:
            rows = [
                "RELEASE KEY IN THREE PARTS",
                "",
                "Any two parts restore the key. One part alone reveals nothing.",
                "",
                "Before you start:",
                "  - you are alone, no call, no shared or recorded screen",
                "  - three envelopes, marked 1, 2 and 3 and with the date of today",
                "  - the phone stays away: no photo of a part",
                "",
                "Ctrl-C stops at any time.",
            ]
            if file_vault_is_off():
                rows += ["", "FileVault is off on this Mac. Turn it on first: System Settings, Privacy & Security, FileVault. A thief of the Mac then cannot read its disk."]
            screen.ask(screen.show(rows), "Enter to read the key from the keychain: ")
            screen.show(["Reading the key and making a signature to prove it ...", "", KEYCHAIN_QUESTION])
            secret = keychain_read()
            if not prove(secret, options):
                raise Stop("the key in the keychain is not the release key %s: nothing was made" % options.key_id)
            parts = make_parts(secret, options.key_id)
            wipe(secret)
            date = datetime.date.today().isoformat()
            for part in parts:
                give_part(screen, part, date, given, options.printer)
                wipe(part.share)
            with undisturbed():
                finished = True
                options.after += ["GOOD: all three parts are right, each was read back. Set %s, key %s." % (parts[0].set_name(), options.key_id)]
                if given.loose:
                    options.after += ["DESTROY every other sheet, page and stick of today: copies of part %s were begun and not read back." % ", ".join(map(str, sorted(given.loose)))]
                options.after += ["Is there a backup of the Android key? It opens with the OLD parts only. Make a new one now, with two of the new parts: %s backup FILE" % own_command("release_key_android.sh")]
                options.after += ["When that says GOOD too, destroy what is not of set %s: the older parts and every copy of the older backup." % parts[0].set_name()]
                options.after += ["Close the envelopes then: 1 at home, 2 in a bank box or safe, 3 with a person you trust."]
                options.after += ["Once a year: " + own_command("release_key_check.sh")]
    finally:
        if given.out and not finished:
            say("NOT FINISHED. Copies of part %s of today may exist (sheets, sticks, printed pages)." % ", ".join(map(str, sorted(given.out))))
            say("Destroy them all: two of them give the key. Then start again. The key in the keychain is unchanged.")
    return 0


def command_check(options):
    backup = Backup(read_file(options.file, "the backup"), options.file) if options.file else None
    find_signer(options.bin)
    if backup:
        find_programs(options.bin, ("azlin_keybox",))
        backup.check_release_key(options, "Make it again: %s backup FILE" % own_command("release_key_android.sh"))
        check_certificate(backup.certificate, options)
    with Screen() as screen:
        first, second, secret = ask_pair(screen, options)
        tested = [first, second]
        title = "PARTS %d AND %d GIVE THE RELEASE KEY. The third part, if it is here:" % (first.number, second.number)
        third = ask_part(screen, tested, options.key_id, title, optional=True)
        if third:
            again = join_shares(first.number, first.share, third.number, third.share)
            if not hmac.compare_digest(again, secret):
                raise Stop("parts %d and %d are good, part %d is not. Make three new parts, and destroy these when the new ones are finished" % (first.number, second.number, third.number))
            tested.append(third)
        if backup:
            if backup.set_name != first.set_name():
                raise Stop("parts %d and %d are good, but the backup %s belongs to set %s and not to theirs, %s. Make it again: %s backup FILE"
                           % (first.number, second.number, options.file, backup.set_name, first.set_name(), own_command("release_key_android.sh")))
            screen.show(["The parts are good. Opening the backup of the Android key ..."])
            backup.open(second_secret(secret, first), options)
        wipe(secret)
    numbers = sorted(part.number for part in tested)
    say("GOOD: parts %s of set %s give the release key %s." % (" and ".join(map(str, numbers)), first.set_name(), options.key_id))
    if backup:
        say("GOOD: they open the backup of the Android key too. SHA-256 of its certificate: %s" % hashlib.sha256(backup.certificate).hexdigest())
    else:
        say("The backup of the Android key was not tested: %s FILE" % own_command("release_key_check.sh"))
    say("Bring the parts back to their places." if third else "Part %d was NOT tested. Bring the parts back to their places." % (6 - sum(numbers)))
    return 0


def command_restore(options):
    for name in (SERVICE, SERVICE + "-part1"):
        if keychain_has(name):
            raise Stop("this Mac has the entry %s in its keychain already. Nothing was changed. %s" % (name, REPLACE))
    with Screen() as screen:
        first, second, secret = ask_pair(screen, options)
        screen.show(["The parts give the release key. Storing it in the keychain ...", "", KEYCHAIN_QUESTION])
        stored = False
        try:
            with undisturbed():
                keychain_store(secret)
                stored = True
        finally:
            wipe(secret)
            if stored:  # a Ctrl-C while it was stored comes after this
                options.after.append("GOOD: the release key %s is in the keychain (from parts %d and %d). Bring the parts back to their places." % (options.key_id, first.number, second.number))
    return 0


def command_backup_android(options):
    if os.path.lexists(options.file):
        raise Stop("%s is there already. Name a new file" % options.file)
    path = certificate_path(options)
    if not path or not os.path.exists(path):
        raise Stop("the Android certificate is missing: name it with --certificate FILE.pem")
    certificate = unarmored(read_file(path, "the certificate"), b"CERTIFICATE", path)
    pinned = check_certificate(certificate, options)
    find_signer(options.bin)
    find_programs(options.bin, ("azlin_keybox",))
    if not keychain_has(ANDROID_SERVICE):
        raise Stop("this Mac has no Android key in its keychain (%s)" % ANDROID_SERVICE)
    with Screen() as screen:
        rows = ["BACKUP OF THE ANDROID KEY", "", "You need two parts of the release key, of the set that you KEEP. The file opens with the parts of that set only: older parts are wrong here.", "", ANDROID_QUESTION]
        screen.ask(screen.show(rows), "Enter to read the Android key: ")
        text = keychain_get(ANDROID_SERVICE)
        if not text:
            raise Stop("the keychain did not give the Android key. Start again and click Allow")
        if not android_key_fits(text, certificate, "the entry %s in the keychain" % ANDROID_SERVICE):
            raise Stop("%s is not the certificate of the Android key in the keychain. Nothing was written" % path)
        first, second, release = ask_pair(screen, options, " OF THE SET THAT YOU KEEP")
        secret = second_secret(release, first)
        wipe(release)
        screen.show(["Writing %s and opening it again ..." % options.file])
        page = backup_page(secret, text, certificate, first.set_name(), options)
        with undisturbed():
            try:
                file = os.open(options.file, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            except OSError as error:
                raise Stop("%s cannot be written: %s" % (options.file, error.strerror)) from None
            try:
                with os.fdopen(file, "wb") as out:
                    out.write(page)
                    out.flush()
                    os.fsync(out.fileno())
                back = Backup(read_file(options.file, "the backup"), options.file)
                if back.open(secret, options) != text or back.certificate != certificate:
                    raise Stop("the backup gives back something else than was written")
                options.after += [
                    "GOOD: %s holds the Android key. It was opened with parts %d and %d of set %s, and opens with this set only." % (options.file, first.number, second.number, first.set_name()),
                    "SHA-256 of its certificate: %s%s" % (hashlib.sha256(certificate).hexdigest(), "" if pinned else " (release_cert.sha256, which should name it, is not there yet)"),
                    "Copy it to two USB sticks in two places, not into a Git repository: a copy there can never be destroyed.",
                    "Destroy every part and every older backup that is not of set %s." % first.set_name(),
                ]
            except BaseException as error:
                with contextlib.suppress(OSError):
                    os.unlink(options.file)
                raise error if isinstance(error, Stop) else Stop("%s could not be written" % options.file) from None
        wipe(secret)
    return 0


def command_restore_android(options):
    backup = Backup(read_file(options.file, "the backup"), options.file)
    backup.check_release_key(options, "With two parts of that older key it opens: --key-id %s --public FILE, the file with its public key" % backup.release_key)
    check_certificate(backup.certificate, options)
    find_signer(options.bin)
    find_programs(options.bin, ("azlin_keybox",))
    if keychain_has(ANDROID_SERVICE):
        return compare_android(backup, options)
    path = certificate_path(options)
    with Screen() as screen:
        first, _, release = ask_pair(screen, options, " OF SET " + backup.set_name, backup.set_name)
        text = backup.open(second_secret(release, first), options)
        wipe(release)
        screen.show(["The backup is open. Storing the Android key in the keychain and reading it back ...", "", ANDROID_QUESTION])
        with undisturbed():
            keychain_add_android(text)
            back = keychain_get(ANDROID_SERVICE)
            if back is None:
                raise Stop("the keychain did not give the Android key back. Start this again: it then compares what is stored with the backup")
            if not hmac.compare_digest(back, text):
                raise Stop("the entry %s in the keychain is not what was stored. %s is good: it was opened. Delete the entry in the app Keychain Access and start again" % (ANDROID_SERVICE, options.file))
            options.after += ["GOOD: the Android key is in the keychain (%s)." % ANDROID_SERVICE, "SHA-256 of its certificate: %s" % hashlib.sha256(backup.certificate).hexdigest()]
            if path and not os.path.exists(path):
                with contextlib.suppress(OSError), open(path, "xb") as out:
                    out.write(armored(backup.certificate, b"CERTIFICATE"))
                    options.after.append("The certificate was missing and is in %s again." % path)
    return 0


def compare_android(backup, options):
    """The keychain has an Android key: it stays as it is. The backup is not opened for this, and that is said."""
    with Screen() as screen:
        screen.show(["This Mac has an Android key already. Comparing it with the certificate in the backup ...", "", ANDROID_QUESTION])
        text = keychain_get(ANDROID_SERVICE)
        if not text:
            raise Stop("this Mac has an Android key already, and the keychain did not give it for a comparison. Nothing was changed")
        test = "%s %s" % (own_command("release_key_check.sh"), options.file)
        try:
            same = android_key_fits(text, backup.certificate, "the entry %s in the keychain" % ANDROID_SERVICE)
        except Stop as why:
            raise Stop("%s. The backup is not the cause. Prove it first: %s. Then delete the entry in the app Keychain Access and start this again" % (why, test)) from None
        if not same:
            raise Stop("this Mac has ANOTHER Android key in its keychain (%s). Nothing was changed" % ANDROID_SERVICE)
    say("This Mac has the key of the certificate in %s already, and it signs. Nothing was changed." % options.file)
    say("The backup was NOT opened. Test it: %s" % test)
    return 0


# --- the start ---------------------------------------------------------------------------------------------------------


def say(text):
    with contextlib.suppress(OSError):  # the window may be gone
        print(text, flush=True)


def ancestors():
    """The programs above this one, the nearest first."""
    _, out = run([PS, "-axo", "pid=,ppid=,comm="])
    table = {}
    for line in out.decode("utf-8", "replace").splitlines():
        words = line.split(None, 2)
        if len(words) == 3:
            table[int(words[0])] = (int(words[1]), words[2])
    names, pid = [], os.getppid()
    while pid > 1 and pid in table and len(names) < 50:
        pid, name = table[pid]
        names.append(os.path.basename(name).lstrip("-"))
    return names


def windows_are_kept():
    """Whether macOS writes the content of the windows to the disk when an app is quit."""
    return try_run([DEFAULTS, "read", "-g", "NSQuitAlwaysKeepsWindows"])[1].strip() == b"1"


def check_place(above=ancestors, environment=os.environ):
    """The parts are touched only in a window of the app Terminal, with nothing in between that records the screen."""
    if not os.isatty(0) or not os.isatty(1):
        raise Stop("start this in a window of the app Terminal")
    names = above()
    others = [name for name in names if name not in ("zsh", "bash", "sh", "fish", "login", "Terminal")]
    if others or "Terminal" not in names or environment.get("TERM_PROGRAM") != "Apple_Terminal" or os.getuid() == 0:
        raise Stop("start this yourself in a new window of the app Terminal, without %s in between" % (others[0] if others else "sudo or another terminal"))
    if windows_are_kept():
        raise Stop("macOS would write the content of this window to the disk. First: System Settings, Desktop & Dock, turn on 'Close windows when quitting an application'")
    left = [name for name in os.listdir("/Volumes") if re.match(r"^AZKEY[0-9A-F]{8}$", name) and os.path.ismount(os.path.join("/Volumes", name))]
    if left:
        raise Stop("the RAM disk %s of a run that was killed is still there. Eject it in the Finder first" % left[0])


def leave(number, _):
    """The first of the signals that end a program: clean up, and let no second one disturb that."""
    for ending in ENDINGS:
        signal.signal(ending, signal.SIG_IGN)
    raise KeyboardInterrupt if number == signal.SIGINT else Stop("the program was ended from outside, or its window was closed")


COMMANDS = {
    "split": lambda options: command_split(options),
    "check": lambda options: command_check(options),
    "restore": lambda options: command_restore(options),
    "backup-android": lambda options: command_backup_android(options),
    "restore-android": lambda options: command_restore_android(options),
}


def main(arguments):
    parser = argparse.ArgumentParser(prog="release_key", description="The release key in three parts, any two restore it. Guide: KEY_CUSTODY.md")
    parser.add_argument("command", choices=COMMANDS)
    parser.add_argument("file", nargs="?", help="the backup of the Android key (check, backup-android, restore-android)")
    parser.add_argument("--bin", help="folder with your own build of azlin_sign, azlin_verify and azlin_keybox")
    parser.add_argument("--certificate", help="the certificate of the Android key (PEM)")
    parser.add_argument("--printer", help="address of the printer: ipps://...")
    parser.add_argument("--public", default=PUBLIC_FILE, help="file with the public key (hex)")
    parser.add_argument("--key-id", default=KEY_ID, help="id of the public key")
    options = parser.parse_intermixed_args(arguments)  # FILE may stand before or after the options
    if options.command in ("backup-android", "restore-android") and not options.file:
        parser.error("name the file of the backup")
    if options.command in ("split", "restore") and options.file:
        parser.error("%s takes no file" % options.command)
    options.after = []  # what is said when the screen is closed, however the command ends
    os.umask(0o077)
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    for ending in ENDINGS:
        signal.signal(ending, leave)
    signal.signal(signal.SIGTSTP, signal.SIG_IGN)
    try:
        check_place()
        return COMMANDS[options.command](options)
    except KeyboardInterrupt:
        if any(text.startswith("GOOD") for text in options.after):
            return 0
        say("Stopped.")
        return 130
    except Stop as why:
        say("STOP: %s" % (str(why)[0].upper() + str(why)[1:]))
        return 1
    except Exception as error:  # a traceback could show what the program held
        trace = error.__traceback__
        while trace.tb_next:
            trace = trace.tb_next
        say("STOP: an error in the program (%s, line %d)" % (type(error).__name__, trace.tb_lineno))
        return 1
    finally:
        for text in options.after:
            say(text)


if __name__ == "__main__":
    os._exit(main(sys.argv[1:]))  # at once: a late signal finds no half ended program
