#!/usr/bin/env python3
"""release_sign.py: the release key of the Android apps, on the owner's Mac only (standard library, /usr/bin/openssl, the login keychain).

    release_sign.py create CERT.pem            make the key once: RSA 4096 into the keychain, the public certificate into CERT.pem
    release_sign.py cert CERT.pem              the certificate's SHA-256, the line people compare (apksigner verify --print-certs shows it)
    release_sign.py sign CERT.pem IN.apk OUT.apk [IN2.apk OUT2.apk ...]

Android takes an update only from the signer of the installed app, and it compares the CERTIFICATE: a lost key, or a certificate made
again from the same key, means a new app for everybody. After `create`, make the backup the key policy asks for, commit CERT.pem (it is
public) and write its SHA-256 into scripts/android/release_cert.sha256: from then on `sign` takes no other certificate. A lost CERT.pem
is taken out of a published APK, never made again.

The secret never stands in a file, an argument or an environment variable: it goes from openssl through a pipe into the keychain item
"azlin-android-signing-key" (account "azlin-release") and back the same way. The item trusts no program, so macOS asks the owner each
time the key is read, as long as he clicks Allow: Always Allow opens the key to every program of his account. `sign` writes APK Signature Scheme v2, which every Android this project supports (API 24 and later) checks; the
signature of a debug build is taken off first. RSA, because Google Play takes no other kind of upload key; a later key can take over
through the scheme's rotation (v3).
"""
import base64
import binascii
import hashlib
import os
import pathlib
import re
import struct
import subprocess
import sys

ACCOUNT, ITEM = "azlin-release", "azlin-android-signing-key"
OPENSSL = "/usr/bin/openssl"
SECURITY = "/usr/bin/security"      # by its full path: the first `security` of a PATH would be handed the key
NOT_FOUND = 44      # errSecItemNotFound, -25300, as an exit code
PIN = pathlib.Path(__file__).resolve().parent / "release_cert.sha256"
DAYS = 365 * 30
MAX_APK = 1 << 31          # a larger file is no APK of ours
V2_ID = 0x7109871A
BLOCKS = (V2_ID, 0xF05368C0, 0x1B93AD61)      # the signature schemes v2, v3 and v3.1: each lists its signers in the same way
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


def stored():
    """Whether the keychain has the item. Asks for nothing: only the secret itself is behind the question. True is certain. False is not:
    `security` also says "not there" when its search failed or does not look into the keychain the item went to."""
    done = subprocess.run([SECURITY, "find-generic-password", "-a", ACCOUNT, "-s", ITEM], capture_output=True, check=False)
    if done.returncode not in (0, NOT_FOUND):
        raise SignError(f"the keychain does not say whether it has {ITEM}: {done.stderr.decode(errors='replace').strip()[:200]}")
    return done.returncode == 0


def load_key():
    print("macOS asks for the key now: click Allow, never Always Allow", file=sys.stderr, flush=True)
    text = run([SECURITY, "find-generic-password", "-a", ACCOUNT, "-s", ITEM, "-w"])
    try:
        der = base64.b64decode(text.strip(), validate=True)
    except binascii.Error:
        raise SignError(f"the keychain item {ITEM} holds no key") from None
    return b"-----BEGIN PRIVATE KEY-----\n" + base64.encodebytes(der) + b"-----END PRIVATE KEY-----\n"


def pinned():
    """The SHA-256 the repo names for the release certificate, None before there is one."""
    if not PIN.exists():
        return None
    found = re.findall(r"(?<![0-9a-f])[0-9a-f]{64}(?![0-9a-f])", PIN.read_text(encoding="utf-8", errors="replace").lower().replace(":", ""))
    if len(found) != 1:
        raise SignError(f"{PIN.name} does not hold one SHA-256")
    return found[0]


def check_pin(cert_path):
    """The certificate is the one the repo names, when it names one."""
    if pinned() not in (None, hashlib.sha256(certificate(cert_path)[0]).hexdigest()):
        raise SignError(f"{cert_path} is not the certificate {PIN.name} names: installed apps would refuse the update. Never change {PIN.name}")


def check_stored_key(cert_path):
    """The key the keychain gives back is the one of the certificate."""
    if public_key_of(load_key()) != certificate(cert_path)[1]:
        raise SignError(f"{cert_path} is not the certificate of the key in the keychain")


def create(cert_path):
    """The certificate is on the disk before the key is in the keychain: whatever stops this, there is never a key without one. Run
    again after a refused question, it only does the check that is left."""
    path = pathlib.Path(cert_path)
    if stored():
        if path.exists():
            check_pin(cert_path)
            check_stored_key(cert_path)
            return "the key was in the keychain already"
        # a pinned key is in use or about to be: nobody is told how to delete it
        way_out = "" if pinned() else f". Only if nothing was ever signed with this key, delete {ITEM} in Keychain Access and run this again"
        raise SignError(f"the keychain has {ITEM} already, but {cert_path} is missing: put the certificate back (from the repo, the backup or "
                        f"a published APK). A new one, or a second key, would lock every installed app out of updates{way_out}")
    if pinned():
        raise SignError(f"the release key was made already ({PIN.name} names its certificate), but this keychain does not have it: put the backup "
                        "of the key back. A second key would lock every installed app out of updates")
    if path.exists():
        raise SignError(f"{cert_path} exists, but this keychain does not find its key: look for {ITEM} in Keychain Access first, then put the "
                        "backup of the key back. Only if that key was never stored (an earlier run stopped half way), delete the file and run "
                        "this again")
    pem = run([OPENSSL, "genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:4096"])
    cert = run([OPENSSL, "req", "-new", "-x509", "-sha512", "-days", str(DAYS), "-subj", "/CN=Azlin", "-key", "KEY"], secret=pem)
    der = b"".join(line for line in pem.splitlines() if not line.startswith(b"-----"))
    # `security -i` reads the command from its input, so the secret is no argument; it takes lines of up to 4,000 characters
    line = f'add-generic-password -a {ACCOUNT} -s {ITEM} -T "" -w {der.decode()}\n'.encode()
    if len(line) > 4000:
        raise SignError("the key does not fit into one keychain command")
    with open(path, "xb") as f:          # an existing file is never written over
        f.write(cert)
        f.flush()
        os.fsync(f.fileno())
    try:
        run([SECURITY, "-i"], data=line)
    except SignError:
        if not stored():
            path.unlink()                # the key was refused and is not there: the next run starts afresh
        raise
    # from here on the key counts as stored, whatever a search says: its certificate is never deleted
    if not stored():
        raise SignError(f"the keychain took the key but does not find it again: keep {cert_path}, and look for {ITEM} in Keychain Access")
    check_stored_key(cert_path)
    return "the key is in the keychain"


def public_key_of(pem):
    return run([OPENSSL, "pkey", "-pubout", "-outform", "DER", "-in", "KEY"], secret=pem)


def certificate(cert_path):
    """(certificate, its public key), both DER."""
    pem = pathlib.Path(cert_path).read_bytes()
    der = run([OPENSSL, "x509", "-outform", "DER"], data=pem)
    public = run([OPENSSL, "x509", "-noout", "-pubkey"], data=pem)
    return der, run([OPENSSL, "pkey", "-pubin", "-outform", "DER"], data=public)


def places(apk):
    """Where the signing block begins, the central directory and the end record. Without a signing block the first two are the same."""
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
    return end, offset, at


def part(data, at):
    """(the bytes behind their length at `at`, where the next thing begins)"""
    if at + 4 > len(data):
        raise SignError("the APK's signing block is damaged")
    end = at + 4 + struct.unpack_from("<I", data, at)[0]
    if end > len(data):
        raise SignError("the APK's signing block is damaged")
    return data[at + 4:end], end


def signers(apk):
    """The SHA-256 of the certificate of everybody who signed an APK, as `apksigner verify --print-certs` shows it. Empty: it has no signature
    that a phone from Android 7 on reads. This says who signed; the phone checks whether the signature is right."""
    start, offset, _ = places(apk)
    found, at = set(), start + 8
    while at < offset - 24:
        size, scheme = struct.unpack_from("<QI", apk, at)
        if size < 4 or at + 8 + size > offset - 24:
            raise SignError("the APK's signing block is damaged")
        if scheme in BLOCKS:
            everybody, _ = part(apk[at + 12:at + 8 + size], 0)
            next_one = 0
            while next_one < len(everybody):
                signer, next_one = part(everybody, next_one)
                signed_data, _ = part(signer, 0)
                _, behind_digests = part(signed_data, 0)
                certificates, _ = part(signed_data, behind_digests)
                found.add(hashlib.sha256(part(certificates, 0)[0]).hexdigest())
        at += 8 + size
    return found


def sections(apk):
    """(entries, central directory, end record) of an APK without its signing block."""
    end, offset, at = places(apk)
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
        print(f"{create(argv[1])} ({ITEM}), the certificate in {argv[1]}")
        if not pinned():
            print(f"Now commit the certificate, and its SHA-256 as scripts/android/{PIN.name}")
        print("This keychain may hold the only copy of the key. Publish nothing that is signed with it before there is a backup")
        argv = ["cert", argv[1]]
    if len(argv) == 2 and argv[0] == "cert":
        print("SHA-256 " + hashlib.sha256(certificate(argv[1])[0]).hexdigest())
        return 0
    if len(argv) >= 4 and len(argv) % 2 == 0 and argv[0] == "sign":
        cert, public = certificate(argv[1])
        check_pin(argv[1])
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
            print(f"signed  {target}, made from {os.path.basename(source)} with SHA-256 {hashlib.sha256(apk).hexdigest()}")
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except (SignError, OSError) as e:
        sys.exit(f"release_sign: {e}")
