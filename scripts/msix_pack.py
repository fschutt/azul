#!/usr/bin/env python3
"""msix_pack.py: a Windows package (.msix) without the tools of Windows.

    msix_pack.py <app> <program.exe> <out.msix> --publisher "CN=..." [--version 0.3.0] [--build 0] [--arch x64] [--pri resources.pri]
                 [--sign "osslsigncode sign -pkcs12 cert.p12 -h sha256 -ts http://TIME_SERVER -in {in} -out {out}"]
    msix_pack.py check <file.msix>          reads the package again and recomputes every hash

An MSIX is a zip (Open Packaging Conventions) with three files of its own: AppxManifest.xml (scripts/appx_manifest.py), [Content_Types].xml, and
AppxBlockMap.xml with the SHA-256 of every 64 KiB of every file, which Windows compares while it installs. A package WITHOUT a signature cannot
be installed, on no Windows and by no switch: until there is a certificate, the download is the .zip with the .exe. `--sign` is the command that
signs ({in} and {out} are filled in); it has the key, this program does not.

The same input gives the same bytes: the times in the zip are fixed.
"""
import argparse
import base64
import hashlib
import os
import pathlib
import re
import shlex
import struct
import subprocess
import sys
import tempfile
import zipfile
import zlib
from xml.etree import ElementTree
from xml.sax.saxutils import quoteattr

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import app_bundle  # noqa: E402
import app_icons  # noqa: E402
import app_meta  # noqa: E402
import appx_manifest  # noqa: E402

BLOCK = 65536
SHA256_URI = "http://www.w3.org/2001/04/xmlenc#sha256"
MAP_NS = "http://schemas.microsoft.com/appx/2010/blockmap"
OWN = ("AppxManifest.xml", "AppxBlockMap.xml", "[Content_Types].xml", "AppxSignature.p7x")
TYPES = {"exe": "application/x-msdownload", "dll": "application/x-msdownload", "png": "image/png", "xml": "application/vnd.ms-appx.manifest+xml",
         "pri": "application/octet-stream", "txt": "text/plain", "cact": "application/octet-stream"}
STORED = ("png",)                  # packed already
TIME, DATE = 0, (46 << 9) | (1 << 5) | 1     # 1 January 2026, 00:00


class PackError(Exception):
    """No package was made, or the one that was read is not right."""


def packed(name, data):
    """(method, bytes in the zip, [(hash, size of the packed block or None)]). Each block is packed so that it can be read alone."""
    blocks = [data[i:i + BLOCK] for i in range(0, len(data), BLOCK)]
    hashes = [base64.b64encode(hashlib.sha256(b).digest()).decode() for b in blocks]
    if name.rsplit(".", 1)[-1].lower() in STORED or not data:
        return 0, data, [(h, None) for h in hashes]
    deflate = zlib.compressobj(9, zlib.DEFLATED, -15)
    parts = [deflate.compress(b) + deflate.flush(zlib.Z_FULL_FLUSH) for b in blocks]
    # the end of the stream belongs to no block
    return 8, b"".join(parts) + deflate.flush(zlib.Z_FINISH), [(h, len(p)) for h, p in zip(hashes, parts)]


def check_name(name):
    if not name or name.startswith("/") or ".." in name.split("/") or any(ord(c) < 33 or ord(c) > 126 or c in '\\:*?"<>|%' for c in name):
        raise PackError(f"{name!r} is no name for a file of a package")
    return name


def block_map(files):
    """AppxBlockMap.xml of [(name, size, length of the local header, blocks)]."""
    rows = []
    for name, size, header, blocks in files:
        inner = "".join(f'<Block Hash="{h}"{"" if s is None else f" Size={quoteattr(str(s))}"}/>' for h, s in blocks)
        rows.append(f"<File Name={quoteattr(name.replace('/', chr(92)))} Size=\"{size}\" LfhSize=\"{header}\">{inner}</File>")
    return (f'<?xml version="1.0" encoding="UTF-8" standalone="no"?>\r\n<BlockMap xmlns="{MAP_NS}" HashMethod="{SHA256_URI}">' + "".join(rows) + "</BlockMap>").encode()


def content_types(names):
    kinds = sorted({n.rsplit(".", 1)[-1].lower() for n in names})
    unknown = [k for k in kinds if k not in TYPES]
    if unknown:
        raise PackError(f"no content type is known for .{', .'.join(unknown)}")
    rows = "".join(f'<Default Extension="{k}" ContentType="{TYPES[k]}"/>' for k in kinds)
    return ('<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\r\n<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">' + rows
            + '<Override PartName="/AppxBlockMap.xml" ContentType="application/vnd.ms-appx.blockmap+xml"/></Types>').encode()


class Zip:
    """The zip as the format wants it: names in ASCII, no extra fields, the files one after the other."""

    def __init__(self):
        self.out, self.central, self.count = bytearray(), bytearray(), 0

    def add(self, name, data, method, body):
        raw = name.encode("ascii")
        fields = struct.pack("<HHHHHIIIHH", 20, 0, method, TIME, DATE, zlib.crc32(data), len(body), len(data), len(raw), 0)
        at = len(self.out)
        header = b"PK\x03\x04" + fields + raw
        self.out += header + body
        self.central += b"PK\x01\x02" + struct.pack("<H", 20) + fields + struct.pack("<HHHII", 0, 0, 0, 0, at) + raw
        self.count += 1
        return len(header)

    def done(self):
        if len(self.out) >= 1 << 32:
            raise PackError("the package is larger than 4 GB")
        end = b"PK\x05\x06" + struct.pack("<HHHHIIH", 0, 0, self.count, self.count, len(self.central), len(self.out), 0)
        return bytes(self.out + self.central + end)


def pack(files):
    """The bytes of a package with {name: bytes}; AppxManifest.xml is one of them."""
    if "AppxManifest.xml" not in files:
        raise PackError("a package has an AppxManifest.xml")
    if any(name in files for name in OWN[1:]):
        raise PackError("the block map, the types and the signature are made here")
    lower = [check_name(n).lower() for n in files]
    if len(set(lower)) != len(lower):
        raise PackError("two files have one name for Windows")
    need_files(files)
    out, listed = Zip(), []
    for name in sorted(files, key=lambda n: (n == "AppxManifest.xml", n)):
        method, body, blocks = packed(name, files[name])
        header = out.add(name, files[name], method, body)
        listed.append((name, len(files[name]), header, blocks))
    for name, data in (("AppxBlockMap.xml", block_map(listed)), ("[Content_Types].xml", content_types(files))):
        method, body, _ = packed(name, data)
        out.add(name, data, method, body)
    return out.done()


def need_files(files):
    """Every file that the manifest names is there."""
    tree = ElementTree.fromstring(files["AppxManifest.xml"])
    named = [e.text for e in tree.iter() if e.tag.endswith("}Logo")]
    for element in tree.iter():
        named += [v for k, v in element.attrib.items() if k in ("Executable", "Square150x150Logo", "Square44x44Logo", "Square71x71Logo", "Wide310x150Logo")]
    missing = [n for n in named if n and n.replace("\\", "/") not in files]
    if missing:
        raise PackError(f"the manifest names {', '.join(sorted(set(missing)))}, and the package has no such file")


def alone(piece):
    """The bytes of one packed block, read without the ones before it; nothing when they are no such block."""
    try:
        return zlib.decompressobj(-15).decompress(piece, BLOCK + 1)
    except zlib.error:
        return b""


def check(path):
    """Reads a package with other code than the one that wrote it: what the block map says is recomputed from the bytes in the zip, block by
    block, with a new decompressor for each. The manifest's root element."""
    ns = {"b": MAP_NS}
    with zipfile.ZipFile(path) as z, open(path, "rb") as raw:
        bad = z.testzip()
        if bad:
            raise PackError(f"{bad}: the checksum of the zip is wrong")
        names = z.namelist()
        listed = ElementTree.fromstring(z.read("AppxBlockMap.xml")).findall("b:File", ns)
        in_map = [f.get("Name").replace("\\", "/") for f in listed]
        if sorted(in_map) != sorted(n for n in names if n not in OWN[1:]) or len(set(names)) != len(names):
            raise PackError("the block map does not name the files of the package")
        for entry in listed:
            info = z.getinfo(entry.get("Name").replace("\\", "/"))
            raw.seek(info.header_offset)
            head = raw.read(30)
            length = 30 + int.from_bytes(head[26:28], "little") + int.from_bytes(head[28:30], "little")
            if (int(entry.get("LfhSize")), int(entry.get("Size"))) != (length, info.file_size):
                raise PackError(f"{info.filename}: another size than in the block map")
            raw.seek(info.header_offset + length)
            left, body = info.file_size, raw.read(info.compress_size)
            for block in entry.findall("b:Block", ns):
                want = min(BLOCK, left)
                if block.get("Size") is None:
                    data, body = body[:want], body[want:]
                else:
                    size = int(block.get("Size"))
                    data, body = alone(body[:size]), body[size:]
                if len(data) != want or base64.b64encode(hashlib.sha256(data).digest()).decode() != block.get("Hash"):
                    raise PackError(f"{info.filename}: a block has another hash than in the block map")
                left -= want
            if left:
                raise PackError(f"{info.filename}: blocks are missing")
        return ElementTree.fromstring(z.read("AppxManifest.xml"))


def make(meta, program, publisher, version, build="0", arch="x64", icons=None, pri=None, beside=None):
    """The package of an app: its program, its manifest and its tiles. `beside`: {name: bytes} of what lies next to the program."""
    exe = pathlib.Path(program).read_bytes()
    if exe[:2] != b"MZ":
        raise PackError(f"{program} is no Windows program")
    files = {**appx_manifest.files(meta, publisher, version, build, arch, icons, resources=bool(pri)), f"{meta.package}.exe": exe}
    for name in [n for n in files if n.startswith("Strings/") or n == "priconfig.xml"]:
        del files[name]         # makepri.exe has read them, Windows reads resources.pri
    if pri:
        files["resources.pri"] = pathlib.Path(pri).read_bytes()
    double = sorted(set(files) & set(beside or {}))
    if double:
        raise PackError(f"{', '.join(double)}: made here")
    return pack({**files, **(beside or {})})


def signed_by(signature, publisher):
    """Whether the signature carries a certificate with the name (CN) of `publisher`. Windows installs no package with another one."""
    name = re.search(r'(?:^|, )CN=("[^"]+"|[^,]+)', publisher)
    name = name.group(1).strip('"') if name else ""
    # the name in a certificate: the identifier 2.5.4.3, the kind of the text, its length, the text
    texts = [(kind, name.encode(code, "replace")) for kind, code in ((0x0c, "utf-8"), (0x13, "ascii"), (0x14, "latin-1"), (0x1e, "utf-16-be"))]
    return any(len(text) < 128 and b"\x06\x03\x55\x04\x03" + bytes((kind, len(text))) + text in signature for kind, text in texts)


def write(path, data, sign=None):
    """Writes the package, signed when there is a command for it, and reads it again. Nothing stays when one of the two fails."""
    path = pathlib.Path(path)
    with tempfile.TemporaryDirectory(prefix="msix-", dir=path.parent) as work:
        unsigned, signed = pathlib.Path(work) / "unsigned.msix", pathlib.Path(work) / "signed.msix"
        unsigned.write_bytes(data)
        done = unsigned
        if sign:
            command = [part.replace("{in}", str(unsigned)).replace("{out}", str(signed)) for part in shlex.split(sign)]
            code = subprocess.run(command, stdout=subprocess.DEVNULL).returncode
            if code or not signed.is_file():
                raise PackError(f"{command[0]} did not sign the package (exit {code})")
            with zipfile.ZipFile(signed) as z:
                if "AppxSignature.p7x" not in z.namelist():
                    raise PackError(f"{command[0]} left the package without a signature")
                publisher = next(e for e in ElementTree.fromstring(z.read("AppxManifest.xml")) if e.tag.endswith("}Identity")).get("Publisher")
                if not signed_by(z.read("AppxSignature.p7x"), publisher):
                    raise PackError(f"the certificate that signed is not the one of {publisher}: Windows would refuse the package")
            done = signed
        check(done)
        os.replace(done, path)


def main(argv):
    if argv[:1] == ["check"] and len(argv) == 2:
        try:
            root = check(argv[1])
        except (PackError, OSError, KeyError, zipfile.BadZipFile, zlib.error, ElementTree.ParseError) as e:
            print(f"msix_pack: {argv[1]}: {e}", file=sys.stderr)
            return 1
        identity = next(e for e in root if e.tag.endswith("}Identity"))
        print(f"good: {identity.get('Name')} {identity.get('Version')} of {identity.get('Publisher')}")
        return 0
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("app")
    ap.add_argument("program")
    ap.add_argument("out")
    ap.add_argument("--publisher", required=True)
    ap.add_argument("--version", default=app_bundle.release_version())
    ap.add_argument("--build", default="0")
    ap.add_argument("--arch", default="x64", choices=appx_manifest.ARCHITECTURES)
    ap.add_argument("--pri")
    ap.add_argument("--sign")
    args = ap.parse_args(argv)
    try:
        write(args.out, make(app_meta.find(args.app), args.program, args.publisher, args.version, args.build, args.arch, pri=args.pri), args.sign)
    except (PackError, app_meta.MetaError, app_icons.IconError, OSError) as e:
        print(f"msix_pack: {e}", file=sys.stderr)
        return 1
    print(f"{args.out}: {'signed' if args.sign else 'NOT signed: Windows installs it only with a signature'}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
