#!/usr/bin/env python3
"""release_sign.py: the release key of the Android apps, on the owner's Mac only (standard library, /usr/bin/openssl, the login keychain).

    release_sign.py create CERT.pem            make the key once: RSA 4096 into the keychain, the public certificate into CERT.pem
    release_sign.py cert CERT.pem              the certificate's SHA-256, the line people compare (apksigner verify --print-certs shows it)
    release_sign.py sign CERT.pem IN.apk OUT.apk [IN2.apk OUT2.apk ...]

Android takes an update only when it is signed with the key of the installed app: a lost key means a new app for everybody. After
`create`, make the backup the key policy asks for.

The secret never stands in a file, an argument or an environment variable: it goes from openssl through a pipe into the keychain item
"azlin-android-signing-key" (account "azlin-release") and back the same way. The item trusts no program, so macOS asks the owner each
time a key is read. `sign` writes APK Signature Scheme v2, which every Android this project supports (API 24 and later) checks; the
signature of a debug build is taken off first. RSA, because Google Play takes no other kind of upload key; a later key can take over
through the scheme's rotation (v3).
"""
import base64
import hashlib
import os
import pathlib
import struct
import subprocess
import sys

ACCOUNT, ITEM = "azlin-release", "azlin-android-signing-key"
OPENSSL = "/usr/bin/openssl"
DAYS = 365 * 30
MAX_APK = 1 << 31          # a larger file is no APK of ours
V2_ID = 0x7109871A
RSA_PKCS1_SHA512 = 0x0104
MAGIC = b"APK Sig Block 42"
CHUNK = 1 << 20


class SignError(Exception):
    """Says what is wrong in one line."""


def run(args, data=b"", secret=None):
    """The output of a program. `secret` is handed over as an open file: the argument KEY becomes its /dev/fd path."""
    fds = ()
    if secret is not None:
        read, write = os.pipe()
        os.write(write, secret)      # about 3 KiB: a pipe holds at least 16
        os.close(write)
        fds = (read,)
        args = [f"/dev/fd/{read}" if a == "KEY" else a for a in args]
    try:
        done = subprocess.run(args, input=data, capture_output=True, pass_fds=fds, check=False)
    finally:
        for fd in fds:
            os.close(fd)
    if done.returncode != 0:
        raise SignError(f"{os.path.basename(args[0])} {args[1]}: {done.stderr.decode(errors='replace').strip()[:300]}")
    return done.stdout


def keychain():
    """The keychain a test names, else none: `security` takes the login keychain."""
    path = os.environ.get("AZ_TEST_KEYCHAIN")
    return [path] if path else []


def stored():
    return subprocess.run(["security", "find-generic-password", "-a", ACCOUNT, "-s", ITEM, *keychain()],
                          capture_output=True, check=False).returncode == 0


def load_key():
    der = run(["security", "find-generic-password", "-a", ACCOUNT, "-s", ITEM, "-w", *keychain()])
    return b"-----BEGIN PRIVATE KEY-----\n" + base64.encodebytes(base64.b64decode(der.strip(), validate=True)) + b"-----END PRIVATE KEY-----\n"


def create(cert_path):
    if stored():
        raise SignError(f"the keychain has the item {ITEM} already: a second key would lock every installed app out of updates")
    if pathlib.Path(cert_path).exists():
        raise SignError(f"{cert_path} exists")
    pem = run([OPENSSL, "genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:4096"])
    cert = run([OPENSSL, "req", "-new", "-x509", "-sha512", "-days", str(DAYS), "-subj", "/CN=Azlin", "-key", "KEY"], secret=pem)
    der = b"".join(line for line in pem.splitlines() if not line.startswith(b"-----"))
    # `security -i` reads the command from its input, so the secret is no argument; it takes lines of up to 4,000 characters
    trust = "-A" if keychain() else '-T ""'      # a test's own keychain asks nobody
    line = f'add-generic-password -a {ACCOUNT} -s {ITEM} {trust} -w {der.decode()} {" ".join(keychain())}\n'.encode()
    if len(line) > 4000:
        raise SignError("the key does not fit into one keychain command")
    run(["security", "-i"], data=line)
    if public_key_of(load_key()) != public_key_of(pem):
        raise SignError("the keychain gave back another key than the one it was given")
    pathlib.Path(cert_path).write_bytes(cert)


def public_key_of(pem):
    return run([OPENSSL, "pkey", "-pubout", "-outform", "DER", "-in", "KEY"], secret=pem)


def certificate(cert_path):
    """(certificate, its public key), both DER."""
    pem = pathlib.Path(cert_path).read_bytes()
    der = run([OPENSSL, "x509", "-outform", "DER"], data=pem)
    public = run([OPENSSL, "x509", "-noout", "-pubkey"], data=pem)
    return der, run([OPENSSL, "pkey", "-pubin", "-outform", "DER"], data=public)


def sections(apk):
    """(entries, central directory, end record) of an APK without its signing block."""
    at = apk.rfind(b"PK\x05\x06", max(0, len(apk) - 65557))
    if at < 0 or at + 22 > len(apk):
        raise SignError("no ZIP end record: not an APK")
    size, offset, comment = struct.unpack_from("<IIH", apk, at + 12)
    if at + 22 + comment != len(apk) or offset + size != at:
        raise SignError("the ZIP end record does not fit the file")
    end = offset
    if apk[offset - 16:offset] == MAGIC:
        block = struct.unpack_from("<Q", apk, offset - 24)[0]
        end = offset - block - 8
        if end < 0 or struct.unpack_from("<Q", apk, end)[0] != block:
            raise SignError("the APK's old signing block is damaged")
    if any(name.startswith("META-INF/") and name.endswith((".RSA", ".SF", ".EC")) for name in names(apk[offset:at])):
        raise SignError("the APK has a v1 signature inside: build it again without")
    return apk[:end], apk[offset:at], apk[at:]


def names(directory):
    at = 0
    while directory[at:at + 4] == b"PK\x01\x02":
        name, extra, comment = struct.unpack_from("<HHH", directory, at + 28)
        yield directory[at + 46:at + 46 + name].decode("utf-8", "replace")
        at += 46 + name + extra + comment


def content_digest(parts):
    """The chunked SHA-512 of the signature scheme: every section in pieces of 1 MiB."""
    pieces = []
    for part in parts:
        for at in range(0, len(part), CHUNK):
            piece = part[at:at + CHUNK]
            pieces.append(hashlib.sha512(b"\xa5" + struct.pack("<I", len(piece)) + piece).digest())
    return hashlib.sha512(b"\x5a" + struct.pack("<I", len(pieces)) + b"".join(pieces)).digest()


def lp(*parts):
    """The parts with their common length in front."""
    data = b"".join(parts)
    return struct.pack("<I", len(data)) + data


def signed(apk, cert, public, sign):
    """The APK with a v2 signature; `sign` signs bytes with the key of `cert`."""
    entries, directory, end = sections(apk)
    end = end[:16] + struct.pack("<I", len(entries)) + end[20:]      # the digest is of the file without the block
    digest = content_digest([entries, directory, end])
    algorithm = struct.pack("<I", RSA_PKCS1_SHA512)
    data = lp(lp(algorithm, lp(digest))) + lp(lp(cert)) + lp()
    signer = lp(data) + lp(lp(algorithm, lp(sign(data)))) + lp(public)
    value = lp(lp(signer))
    pair = struct.pack("<QI", len(value) + 4, V2_ID) + value
    size = struct.pack("<Q", len(pair) + 24)
    block = size + pair + size + MAGIC
    end = end[:16] + struct.pack("<I", len(entries) + len(block)) + end[20:]
    return entries + block + directory + end


def main(argv):
    if len(argv) == 2 and argv[0] == "create":
        create(argv[1])
        print(f"the key is in the keychain ({ITEM}), the certificate in {argv[1]}")
        argv = ["cert", argv[1]]
    if len(argv) == 2 and argv[0] == "cert":
        print("SHA-256 " + hashlib.sha256(certificate(argv[1])[0]).hexdigest())
        return 0
    if len(argv) >= 4 and len(argv) % 2 == 0 and argv[0] == "sign":
        cert, public = certificate(argv[1])
        key = load_key()
        if public_key_of(key) != public:
            raise SignError(f"{argv[1]} is not the certificate of the key in the keychain")
        for source, target in zip(argv[2::2], argv[3::2]):
            if os.path.getsize(source) > MAX_APK:
                raise SignError(f"{source}: too large")
            apk = pathlib.Path(source).read_bytes()
            out = signed(apk, cert, public, lambda data: run([OPENSSL, "dgst", "-sha512", "-sign", "KEY"], data=data, secret=key))
            pathlib.Path(target + ".part").write_bytes(out)
            os.replace(target + ".part", target)
            print(f"signed  {target}")
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (SignError, OSError) as e:
        sys.exit(f"release_sign: {e}")
