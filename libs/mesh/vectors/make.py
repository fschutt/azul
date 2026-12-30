#!/usr/bin/env python3
"""Makes the signed lists and proofs in this folder with OpenSSL (3.5 or newer) and with nothing of our own code.

The tests of azlin-mesh read the files. They show that the format is the one that is written down here, and that a list or a proof of today still counts in a later
version. Run it again only when the format changes on purpose:

    python3 libs/mesh/vectors/make.py openssl

The seeds are test values: a key is made from one byte, repeated.
"""
import hashlib
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
KINDS = {"ci": 1, "proxy": 2, "storage": 3}
OWNER, FIRST, SECOND, GONE = 0x01, 0x02, 0x03, 0x04
EXPORTER = bytes([7]) * 64
ED25519, ML_DSA_87, SUITE = 1, 3, 3


def two(number):
    return number.to_bytes(2, "big")


class Keys:
    def __init__(self, openssl, folder, byte):
        self.openssl, self.folder = openssl, folder
        seed = bytes([byte]) * 32
        # PKCS #8 with nothing but the seed in it (RFC 8410, RFC 9881).
        ed25519 = bytes.fromhex("302e020100300506032b657004220420") + seed
        ml_dsa = bytes.fromhex("3034020100300b0609608648016503040313") + bytes.fromhex("04228020") + seed
        self.parts = []
        for number, der, public in ((ED25519, ed25519, 32), (ML_DSA_87, ml_dsa, 2592)):
            path = folder / f"{byte}-{number}.der"
            path.write_bytes(der)
            shown = self.run("pkey", "-inform", "DER", "-in", str(path), "-pubout", "-outform", "DER")
            self.parts.append((number, path, shown[-public:]))

    def run(self, *words):
        return subprocess.run([self.openssl, *words], check=True, stdout=subprocess.PIPE, timeout=60).stdout

    def public(self):
        return b"".join(public for _, _, public in self.parts)

    def id(self):
        return hashlib.sha384(b"azlin-mesh-id-1\0" + self.public()).digest()

    def sign(self, domain, message):
        """A signature set of suite 3: both signatures over one text that names the suite, the domain and both keys."""
        ids = [hashlib.sha384(two(number) + two(1) + public).digest()[:16] for number, _, public in self.parts]
        text = b"AZXSIG\x01" + two(SUITE) + two(len(domain)) + domain + two(len(self.parts))
        for (number, _, _), key in zip(self.parts, ids):
            text += two(number) + two(1) + two(32) + key.hex().encode()
        text += len(message).to_bytes(8, "big") + message
        path = self.folder / "message"
        path.write_bytes(text)
        whole = b"AZX\x02\x01" + two(SUITE) + ids[0] + b"\0" + two(len(self.parts))
        for (number, secret, _), key in zip(self.parts, ids):
            signature = self.run("pkeyutl", "-sign", "-rawin", "-keyform", "DER", "-inkey", str(secret), "-in", str(path))
            whole += two(number) + two(1) + key + len(signature).to_bytes(4, "big") + signature
        return whole


def make_list(kind, owner, first, second, gone):
    body = (
        f"azlin-servers 2\nkind {kind}\nnetwork main\nserial 7\nissued 1800000000\norigin {'0a' * 16}\nbefore {'0b' * 48} {'0c' * 48}\n"
        f"server ams.2 {second.id().hex()}\n"
        f"server fra1 {first.id().hex()} 203.0.113.10:443 [2001:db8::10]:8443 | a note\n"
        f"removed {gone.id().hex()} 5\n"
    ).encode()
    return body + b"sig " + owner.sign(b"azlin-servers-1", body).hex().encode() + b"\n"


def make_proof(kind, part, network, own, other):
    message = f"{part}|{kind}|{network}|".encode() + own.id() + other.id() + EXPORTER
    return bytes([2, KINDS[kind], len(network)]) + network.encode() + own.public() + own.sign(b"azlin-mesh-link-1", message)


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: make.py OPENSSL")
    with tempfile.TemporaryDirectory() as folder:
        owner, first, second, gone = (Keys(sys.argv[1], pathlib.Path(folder), byte) for byte in (OWNER, FIRST, SECOND, GONE))
        for kind in KINDS:
            (HERE / f"list-{kind}.txt").write_bytes(make_list(kind, owner, first, second, gone))
            (HERE / f"proof-{kind}.hex").write_text(make_proof(kind, "caller", "main", first, second).hex() + "\n")
        # A client has no id: the place of the other end has the one of the server once more, and no network is named.
        (HERE / "proof-for-client.hex").write_text(make_proof("storage", "for-client", "not-named", first, first).hex() + "\n")


main()
