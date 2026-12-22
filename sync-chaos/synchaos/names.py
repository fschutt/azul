"""The name policy of a synced folder: which remote names may become files here, which are valid
here but not on another system, and which would mislead a person reading them.

A remote name comes from another device or from someone the folder is shared with, so it is
untrusted input. A name that would leave the root, or that this system cannot hold, never becomes
a file: it goes on the problem list with its reason. Nothing is renamed silently, because a renamed
file is a different file to every other device.
"""

import unicodedata

# The engine's own bookkeeping folder at the root of every synced folder. No remote name may
# point into it, or a share participant could overwrite the root marker or the trash.
BOOKKEEPING = (".azsync", ".azlin")

# Windows refuses these as a whole name and as the part before the first dot ("nul.tar.gz").
WINDOWS_DEVICES = {"CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"} | {
    f"{p}{n}" for p in ("COM", "LPT") for n in list("0123456789") + ["\u00b9", "\u00b2", "\u00b3"]
}
WINDOWS_CHARS = set('<>:"|?*\\')
# MAX_PATH without the long-path opt-in, counted the way Windows counts: UTF-16 units.
WINDOWS_MAX_PATH = 259
COMPONENT_MAX_BYTES = 255
PATH_MAX_BYTES = 4096

BIDI = {chr(c) for c in (0x061C, 0x200E, 0x200F, *range(0x202A, 0x202F), *range(0x2066, 0x206A))}
INVISIBLE = {chr(c) for c in (0x00AD, 0x034F, 0x180E, 0x200B, 0x200C, 0x200D, 0x2060, 0xFEFF)}
# Characters that look like a dot or a slash: "invoice\u2024pdf" reads as "invoice.pdf".
LOOKALIKE = {chr(c) for c in (0x2024, 0x2215, 0x2044, 0xFF0F, 0x29F8, 0xFF0E, 0x3002)}
SCRIPTS = ("LATIN", "CYRILLIC", "GREEK", "ARMENIAN", "CHEROKEE")


def _is_control(ch):
    o = ord(ch)
    return o < 0x20 or o == 0x7F or 0x80 <= o <= 0x9F


def _is_undecodable(ch):
    # json and os.fsdecode keep bytes that are not UTF-8 as lone surrogates (surrogateescape).
    return 0xD800 <= ord(ch) <= 0xDFFF


def segment_problem(seg):
    """Why one path segment can be no file name on any system, or None."""
    if seg == "":
        return "an empty path segment"
    if seg in (".", ".."):
        return f"a {seg!r} segment climbs out of its folder"
    if "\0" in seg:
        return "a NUL character"
    if "\\" in seg:
        return "a backslash (a path separator on Windows)"
    if any(_is_undecodable(c) for c in seg):
        return "bytes that are not UTF-8 (an overlong or broken sequence)"
    if any(_is_control(c) for c in seg):
        return "a control character"
    if any(0xFDD0 <= ord(c) <= 0xFDEF or (ord(c) & 0xFFFE) == 0xFFFE for c in seg):
        return "a Unicode noncharacter"
    if len(seg.encode("utf-8")) > COMPONENT_MAX_BYTES:
        return f"a name longer than {COMPONENT_MAX_BYTES} bytes"
    return None


def key_problem(key):
    """Why a remote key can never become a file under the root, or None. The checks run on the
    whole key first (absolute, drive-relative, UNC) because a single segment cannot see them."""
    if not isinstance(key, str) or key == "":
        return "an empty name"
    if key.startswith("/"):
        return "an absolute path"
    if key.startswith("\\\\") or key.startswith("//"):
        return "a network (UNC) path"
    if len(key) >= 2 and key[1] == ":" and key[0].isascii() and key[0].isalpha():
        return "a Windows drive path"
    if key.endswith("/"):
        return "a folder name, not a file"
    if len(key.encode("utf-8", "surrogatepass")) > PATH_MAX_BYTES:
        return f"a path longer than {PATH_MAX_BYTES} bytes"
    segments = key.split("/")
    if segments[0] in BOOKKEEPING:
        return "the folder's own bookkeeping"
    for seg in segments:
        why = segment_problem(seg)
        if why:
            return why
    return None


def windows_problem(key):
    """Why Windows cannot hold this (otherwise valid) key, or None. ':' is refused outright: on
    NTFS "a.txt:x" writes an alternate data stream of a.txt, and "dir/C:x" makes a path that is
    relative to drive C's current folder."""
    for seg in key.split("/"):
        bad = sorted(set(seg) & WINDOWS_CHARS)
        if bad:
            return f"{''.join(bad)!r} is not allowed in a Windows name"
        if seg.endswith(".") or seg.endswith(" "):
            return "a name ending in a dot or a space"
        stem = seg.split(".", 1)[0].rstrip(" ").upper()
        if stem in WINDOWS_DEVICES:
            return f"{stem} is a reserved device name on Windows"
        if len(seg.encode("utf-16-le", "surrogatepass")) // 2 > 255:
            return "a name longer than 255 UTF-16 units"
    if len(key.encode("utf-16-le", "surrogatepass")) // 2 > WINDOWS_MAX_PATH - 40:
        # 40 units for a typical root like C:\Users\<name>\AzDrive\.
        return "a path too long for Windows without long-path support"
    return None


def os_problem(key, system):
    """Why `system` ("windows", "macos", "linux") cannot hold the key, or None."""
    if system == "windows":
        return windows_problem(key)
    return None


def portability(key, here):
    """The other systems that cannot hold a key this system can: a warning, so the user sees
    early that a Windows device will not get the file."""
    return [
        (system, why)
        for system in ("windows", "macos", "linux")
        if system != here
        for why in [os_problem(key, system)]
        if why
    ]


def display_risks(key):
    """Ways a name can mislead a person: direction overrides that reverse the extension,
    invisible characters, look-alike dots and slashes, letters of two scripts in one word."""
    risks = []
    if any(c in BIDI for c in key):
        risks.append("a text-direction control character (the shown extension may be false)")
    if any(c in INVISIBLE for c in key):
        risks.append("an invisible character")
    if any(c in LOOKALIKE for c in key):
        risks.append("a character that looks like a dot or a slash")
    for seg in key.split("/"):
        scripts = set()
        for c in seg:
            if c.isalpha():
                name = unicodedata.name(c, "")
                first = name.split(" ", 1)[0]
                if first in SCRIPTS:
                    scripts.add(first)
        if len(scripts) > 1:
            risks.append(f"letters of {' and '.join(sorted(scripts)).lower()} in one name")
            break
        if seg != seg.strip():
            risks.append("leading or trailing spaces")
            break
    return risks


def escaped(key):
    """The name as a person should see it in the problem list: every risky character written
    as its code point, so a reversed extension cannot hide."""
    out = []
    for c in key:
        if c in BIDI or c in INVISIBLE or c in LOOKALIKE or _is_control(c) or _is_undecodable(c):
            out.append(f"<U+{ord(c):04X}>")
        else:
            out.append(c)
    return "".join(out)


def fold(key, case_insensitive, normalization_insensitive):
    """The key as this disk compares names: NFC on a disk that ignores normalization (APFS,
    HFS+, NTFS through Explorer), and case-folded on one that ignores case. Two remote keys with
    the same fold are one file here."""
    k = key
    if normalization_insensitive:
        k = unicodedata.normalize("NFC", k)
    if case_insensitive:
        k = k.casefold()
        if normalization_insensitive:
            k = unicodedata.normalize("NFC", k)
    return k
