#!/usr/bin/env python3
"""Pack the payload of an rpm again with xz level 9. Usage: recompress_rpm.py <in.rpm> <out.rpm>

nfpm packs the rpm payload with its own xz encoder and an 8 MiB window. The six C++ headers in the
package are 11 MB each and nearly equal. Only the 64 MiB window of xz level 9 sees that.
The amd64 rpm measured on 2026-12-05: nfpm xz 35.7 MB, xz level 9 about 24.5 MB.

The file list, the metadata and the dependencies stay as they are. Four things change:
  main header       payload flags "6" -> "9", and the SHA-256 of the packed payload (same length)
  signature header  the SHA-1 and SHA-256 of the main header, the size, and the MD5 of header and payload
The payload is the cpio archive. It is unpacked and packed again with the system xz.
"""
import hashlib
import struct
import subprocess
import sys

MAGIC = b"\x8e\xad\xe8\x01"
LEAD = 96
SIG_SHA1, SIG_SHA256, SIG_SIZE, SIG_MD5 = 269, 273, 1000, 1004
TAG_PAYLOADCOMPRESSOR, TAG_PAYLOADFLAGS, TAG_PAYLOADDIGEST = 1125, 1126, 5092
STRING, INT32, BIN = 6, 4, 7


def fail(message):
    sys.exit(f"recompress_rpm.py: {message}")


def read_header(buf, off):
    """The entries of the header at `off`, where its data store starts and where the header ends."""
    magic, _reserved, count, size = struct.unpack(">4sIII", buf[off : off + 16])
    if magic != MAGIC:
        fail(f"no rpm header at offset {off}")
    entries = {}
    for i in range(count):
        tag, kind, offset, n = struct.unpack(">IIII", buf[off + 16 + 16 * i : off + 32 + 16 * i])
        entries[tag] = (kind, offset, n)
    store = off + 16 + 16 * count
    return entries, store, store + size


def cstring_at(buf, pos):
    return buf[pos : buf.index(b"\0", pos)]


def main():
    if len(sys.argv) != 3:
        fail("usage: recompress_rpm.py <in.rpm> <out.rpm>")
    data = bytearray(open(sys.argv[1], "rb").read())
    if data[:4] != b"\xed\xab\xee\xdb":
        fail("not an rpm file")

    sig, sig_store, sig_end = read_header(data, LEAD)
    main_off = (sig_end + 7) & ~7
    hdr, hdr_store, hdr_end = read_header(data, main_off)
    payload = bytes(data[hdr_end:])

    compressor = cstring_at(data, hdr_store + hdr[TAG_PAYLOADCOMPRESSOR][1])
    if compressor != b"xz":
        fail(f"the payload is packed with {compressor.decode()}, not xz (set rpm.compression: xz in nfpm.yaml)")
    cpio = subprocess.run(["xz", "-dc"], input=payload, capture_output=True, check=True).stdout
    packed = subprocess.run(["xz", "-9", "-c", "--check=crc32"], input=cpio, capture_output=True, check=True).stdout
    if len(packed) >= len(payload):
        print(f"{sys.argv[1]}: not smaller ({len(payload)} -> {len(packed)} bytes), kept as it was")
        open(sys.argv[2], "wb").write(data)
        return

    # Main header: flags and payload digest, both in place and of the same length.
    flags_at = hdr_store + hdr[TAG_PAYLOADFLAGS][1]
    if cstring_at(data, flags_at) != b"6":
        fail("the payload flags are not '6'")
    data[flags_at] = ord("9")
    kind, offset, n = hdr[TAG_PAYLOADDIGEST]
    digest_at = hdr_store + offset
    if kind != 8 or n != 1 or len(cstring_at(data, digest_at)) != 64:
        fail("the payload digest is not one SHA-256 hex string")
    data[digest_at : digest_at + 64] = hashlib.sha256(packed).hexdigest().encode()
    header = bytes(data[main_off:hdr_end])

    # Signature header: the digests of the main header, the size and the MD5 of header and payload.
    def put_string(tag, text):
        kind, offset, _ = sig[tag]
        at = sig_store + offset
        if kind != STRING or len(cstring_at(data, at)) != len(text):
            fail(f"signature tag {tag} has another form than expected")
        data[at : at + len(text)] = text.encode()

    put_string(SIG_SHA1, hashlib.sha1(header).hexdigest())
    put_string(SIG_SHA256, hashlib.sha256(header).hexdigest())
    kind, offset, _ = sig[SIG_SIZE]
    if kind != INT32:
        fail("the size tag is not an int32")
    struct.pack_into(">I", data, sig_store + offset, len(header) + len(packed))
    kind, offset, n = sig[SIG_MD5]
    if kind != BIN or n != 16:
        fail("the MD5 tag is not 16 bytes")
    data[sig_store + offset : sig_store + offset + 16] = hashlib.md5(header + packed).digest()

    open(sys.argv[2], "wb").write(bytes(data[:hdr_end]) + packed)
    print(f"{sys.argv[1]}: payload {len(payload)} -> {len(packed)} bytes")


if __name__ == "__main__":
    main()
