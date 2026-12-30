#!/usr/bin/env python3
"""Checks one signed document of each kind with OpenSSL, without any code of this repository.

    python3 -I libs/creds/tests/vectors/by_hand.py [--openssl PATH] [--vectors FOLDER]

It needs OpenSSL 3.5 or newer, the first one with ML-DSA-87, and nothing else.

The tests of azlin-creds compare the vector files with what azlin-creds computes. That shows that the code
does today what it did yesterday, and not that it does what planning/tables.md says (section 2.5, "the
signed documents and the bytes a signature covers"). So this program follows that table by hand:

  1. The public keys come out of OpenSSL, from the seeds that the tests use.
  2. The bytes of each document are written down below, field by field, with a CBOR writer of twenty lines.
     They have to be the bytes in the vector file.
  3. The bytes that are signed are put around them, and OpenSSL verifies the Ed25519 and the ML-DSA-87
     signature of the vector file over them.
  4. Then one bit of the message is changed, and both signatures have to be refused. A check that says yes
     to everything would be noticed here.
"""

import argparse
import hashlib
import json
import pathlib
import subprocess
import sys
import tempfile

ED25519, ML_DSA_87 = 1, 3
SUITE = (3).to_bytes(2, "big")


# ---- CBOR (RFC 8949 section 4.2.1), only what these documents need ---------------------------------


def head(major, number):
    if number < 24:
        return bytes([major << 5 | number])
    for size, more in [(1, 24), (2, 25), (4, 26), (8, 27)]:
        if number < 1 << 8 * size:
            return bytes([major << 5 | more]) + number.to_bytes(size, "big")
    raise ValueError(number)


def cbor(value):
    if isinstance(value, int):
        return head(0, value)
    if isinstance(value, bytes):
        return head(2, len(value)) + value
    if isinstance(value, str):
        return head(3, len(value.encode())) + value.encode()
    if isinstance(value, list):
        return head(4, len(value)) + b"".join(cbor(part) for part in value)
    if isinstance(value, dict):
        # Numbers in their shortest form sort by value as their bytes do.
        return head(5, len(value)) + b"".join(cbor(key) + cbor(value[key]) for key in sorted(value))
    raise TypeError(value)


# ---- keys and signatures ---------------------------------------------------------------------------


class OpenSsl:
    def __init__(self, program, folder):
        self.program, self.folder = program, folder

    def run(self, *arguments, stdin=b""):
        return subprocess.run([self.program, *arguments], input=stdin, capture_output=True, timeout=60)

    def public_of(self, private, length):
        """The last bytes of the public key's DER form are the key itself, for both algorithms."""
        done = self.run("pkey", "-inform", "DER", "-pubout", "-outform", "DER", stdin=private)
        if done.returncode != 0:
            sys.exit("openssl made no public key: " + done.stderr.decode())
        return done.stdout, done.stdout[-length:]

    def verifies(self, der, message, signature):
        paths = [self.folder / name for name in ("key.der", "message", "signature")]
        for path, data in zip(paths, (der, message, signature)):
            path.write_bytes(data)
        key, text, sig = map(str, paths)
        done = self.run("pkeyutl", "-verify", "-pubin", "-keyform", "DER", "-inkey", key, "-rawin", "-in", text, "-sigfile", sig)
        said = (done.stdout + done.stderr).decode()
        if done.returncode == 0 and "Signature Verified Successfully" in said:
            return True
        if "Signature Verification Failure" in said:
            return False
        sys.exit("openssl answered neither yes nor no: " + said)


class Key:
    """Key `n` of the tests: the seed of each algorithm is 32 times the byte `n`."""

    def __init__(self, openssl, n):
        seed = bytes([n]) * 32
        ed_private = bytes.fromhex("302e020100300506032b657004220420") + seed
        self.ed_der, self.ed = openssl.public_of(ed_private, 32)
        made = openssl.run("genpkey", "-algorithm", "ML-DSA-87", "-pkeyopt", "hexseed:" + seed.hex(), "-outform", "DER")
        if made.returncode != 0:
            sys.exit("openssl has no ML-DSA-87: " + made.stderr.decode())
        self.ml_der, self.ml = openssl.public_of(made.stdout, 2592)
        self.public = SUITE + self.ed + self.ml
        self.id = hashlib.sha384(b"azlin-signer-id-v1\0" + self.public).digest()
        self.ed_id, self.ml_id = part_id(ED25519, self.ed), part_id(ML_DSA_87, self.ml)


def algorithm(number):
    """The number of an algorithm, and its version, which is 1."""
    return number.to_bytes(2, "big") + b"\0\1"


def part_id(number, public):
    return hashlib.sha384(algorithm(number) + public).digest()[:16]


def with_length(data):
    return len(data).to_bytes(2, "big") + data


def signed_bytes(key, domain, document):
    inner = domain.encode() + b"\0" + document
    names = b"".join(
        algorithm(number) + with_length(part.hex().encode())
        for number, part in [(ED25519, key.ed_id), (ML_DSA_87, key.ml_id)]
    )
    return b"".join(
        [
            b"AZXSIG\1",
            SUITE,
            with_length(b"azlin-seams signature set v1"),
            b"\0\2",
            names,
            len(inner).to_bytes(8, "big"),
            inner,
        ]
    )


def signatures_of(key, signature_set):
    """The two signatures of a set. Everything around them has to be as the table says."""
    begin = b"AZX\2\1" + SUITE + key.ed_id + b"\0" + b"\0\2"
    ed_head = algorithm(ED25519) + key.ed_id + (64).to_bytes(4, "big")
    ml_head = algorithm(ML_DSA_87) + key.ml_id + (4627).to_bytes(4, "big")
    ed, ml = signature_set[50:114], signature_set[138:]
    if signature_set != begin + ed_head + ed + ml_head + ml or len(ml) != 4627:
        sys.exit("the signature set is not laid out as the table says")
    return ed, ml


# ---- the documents ---------------------------------------------------------------------------------

DAY = 86_400
ACCOUNT, MEMBER, DEVICE = b"\x11" * 16, b"\x22" * 16, b"\x33" * 16
EXPORTER = b"\xe7" * 64
PLACE = {1: 58, 2: b"\xb7" * 48, 3: 2}


def h48(name, part):
    framed = b"".join(len(data).to_bytes(8, "little") + data for data in (name.encode(), part))
    return hashlib.sha384(b"azlin-hash48-v1\0" + framed).digest()


def documents(key):
    """(file, row, domain, the key that signs, the document's bytes). `key(n)` is key `n` of the tests."""
    identity, credential, payments, device, app, code = key(1), key(2), key(41), key(31), key(32), key(34)
    yield (
        "credential_cert_v1.json", "cert_fixture_body", "azlin-credential-cert-v1", identity,
        cbor({1: 1, 2: 7, 3: credential.public, 4: identity.id, 5: 50_000, 6: 50_000 + 30 * DAY}),
    )
    yield (
        "credential_v3.json", "credential_device_payload", "azlin-credential-v3", credential,
        cbor({
            0: [13], 1: ACCOUNT, 2: MEMBER, 3: DEVICE, 4: b"\x44" * 16, 5: 3, 7: 100_000, 8: 103_600, 9: 7,
            10: b"\x55" * 16, 13: {1: 1, 2: device.id}, 14: PLACE,
        }),
    )
    yield (
        "credential_v3.json", "credential_app_payload", "azlin-credential-v3", credential,
        cbor({
            0: [13], 1: ACCOUNT, 2: MEMBER, 5: 3, 6: [[1, b"\1" * 16], [4, b"\x09" * 16, 3]], 7: 100_000,
            8: 103_600, 9: 7, 10: b"\x55" * 16, 11: {1: "entra-contoso", 2: 99_940}, 13: {1: 1, 2: app.id},
            14: PLACE,
        }),
    )
    paper = cbor({
        1: ACCOUNT, 2: MEMBER, 3: DEVICE, 4: "group_admin", 5: [b"\1" * 16, b"\5" * 16, b"\x09" * 16],
        6: 100_000, 7: 100_300, 8: device.id, 9: PLACE,
    })
    yield "member_assert_v2.json", "assertion_admin_payload", "azlin-member-assert-v2", credential, paper
    for name, to in [
        ("connection", [1, EXPORTER, 1]),
        ("room", [2, "monday", b"\xc3" * 48]),
        ("service", [3, "mail.azlin.io", b"\x0c" * 16]),
    ]:
        yield (
            "member_assert_v2.json", "assertion_shown_to_a_" + name, "azlin-shown-v1", device,
            cbor({1: h48("azlin-paper-v1", paper), 2: to}),
        )
    for name, whom in [
        ("entitlement_team_payload", [1, ACCOUNT]),
        ("entitlement_for_a_secret_payload", [2, h48("azlin-invitation-v1", b"\x5e" * 32)]),
    ]:
        yield (
            "entitlement_v3.json", name, "azlin-entitlement-v3", payments,
            cbor({
                1: whom, 2: "team", 3: 25, 4: 500 * 2**30, 5: 90, 6: ["audit", "sso", "team"], 7: 20_030 * DAY,
                8: "active", 9: [1, 3], 10: 20_000 * DAY, 11: 7,
            }),
        )
    yield (
        "key_probe_v1.json", "probe_credential_payload", "azlin-key-probe-v1", credential,
        cbor({1: 1, 2: 1, 3: 7, 4: credential.id}),
    )
    yield (
        "refresh_request.json", "refresh_request_device", "azlin-refresh-v2", device,
        ACCOUNT + DEVICE + EXPORTER,
    )
    yield (
        "refresh_request.json", "refresh_request_app", "azlin-app-refresh-v2", app,
        ACCOUNT + b"\x77" * 16 + EXPORTER,
    )
    yield (
        "refresh_request.json", "refresh_request_recovering_code", "azlin-recovery-v1", code,
        ACCOUNT + MEMBER + EXPORTER,
    )


def set_in(row, document):
    """The signature set of a row. A refresh carries it inside; the other rows have it beside the bytes."""
    whole = bytes.fromhex(row["hex"])
    if row["kind"] != "refresh_request":
        if whole != document:
            sys.exit(f"{row['name']}: the bytes are not those of the table\n  file {whole.hex()}\n  hand {document.hex()}")
        return bytes.fromhex(row["expect"])
    begin = b"AZX\2\1" + SUITE
    if whole.count(begin) != 1:
        sys.exit(f"{row['name']}: there is not one signature set in the request")
    at = whole.index(begin)
    return whole[at : at + 4765]


def main():
    here = pathlib.Path(__file__).resolve().parent
    options = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    options.add_argument("--openssl", default="openssl")
    options.add_argument("--vectors", type=pathlib.Path, default=here)
    options = options.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        openssl = OpenSsl(options.openssl, pathlib.Path(folder))
        print(openssl.run("version").stdout.decode().strip())
        made = {}

        def key(n):
            if n not in made:
                made[n] = Key(openssl, n)
            return made[n]

        for file, name, domain, signer, document in documents(key):
            rows = json.loads((options.vectors / file).read_text())
            row = next((row for row in rows if row["name"] == name), None)
            if row is None:
                sys.exit(f"{file} has no row {name}")
            ed, ml = signatures_of(signer, set_in(row, document))
            message = signed_bytes(signer, domain, document)
            changed = message[:-1] + bytes([message[-1] ^ 1])
            for what, der, signature in [("Ed25519", signer.ed_der, ed), ("ML-DSA-87", signer.ml_der, ml)]:
                if not openssl.verifies(der, message, signature):
                    sys.exit(f"{name}: the {what} signature does not verify")
                if openssl.verifies(der, changed, signature):
                    sys.exit(f"{name}: the {what} signature verifies over other bytes too")
            print(f"{domain:26} {name}: both signatures hold")


if __name__ == "__main__":
    main()
