"""Tests of scripts/android/release_sign.py: the signing block of a small APK, with a key made for the test (no keychain)."""
import io
import pathlib
import struct
import subprocess
import sys
import tempfile
import unittest
import zipfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent / "android"))
import release_sign as rs  # noqa: E402


def apk(names=("AndroidManifest.xml", "classes.dex")):
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w") as z:
        for name in names:
            z.writestr(name, name.encode() * 200_000)
    return data.getvalue()


def take(data):
    """(the first length-prefixed part, the rest)"""
    size = struct.unpack_from("<I", data)[0]
    return data[4:4 + size], data[4 + size:]


class Signing(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.key = subprocess.run(["openssl", "genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"], capture_output=True, check=True).stdout
        cls.openssl, rs.OPENSSL = rs.OPENSSL, "openssl"
        cls.public = rs.public_key_of(cls.key)

    @classmethod
    def tearDownClass(cls):
        rs.OPENSSL = cls.openssl

    def sign(self, data):
        return rs.signed(data, b"certificate", self.public,
                         lambda text: rs.run(["openssl", "dgst", "-sha512", "-sign", "KEY"], data=text, secret=self.key))

    def test_the_signature_is_of_the_digest_of_the_file(self):
        plain = apk()
        out = self.sign(plain)
        with zipfile.ZipFile(io.BytesIO(out)) as z:
            self.assertIsNone(z.testzip())
        entries, directory, end = rs.sections(out)
        block = out[len(entries):len(out) - len(directory) - len(end)]
        self.assertEqual(struct.unpack_from("<I", block, 16)[0], rs.V2_ID)
        signer = take(take(block[20:-24])[0])[0]
        data, rest = take(signer)
        signatures, rest = take(rest)
        self.assertEqual(take(rest)[0], self.public)
        digest = take(take(take(data)[0])[0][4:])[0]
        self.assertEqual(digest, rs.content_digest(rs.sections(plain)))
        with tempfile.TemporaryDirectory() as d:
            sig, pub = pathlib.Path(d, "sig"), pathlib.Path(d, "pub")
            sig.write_bytes(take(take(signatures)[0][4:])[0])
            pub.write_bytes(self.public)
            done = subprocess.run(["openssl", "dgst", "-sha512", "-verify", str(pub), "-keyform", "DER", "-signature", str(sig)], input=data, capture_output=True)
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_signing_again_replaces_the_signature(self):
        once = self.sign(apk())
        self.assertEqual(self.sign(once), once)

    def test_what_is_no_plain_apk_is_refused(self):
        whole = apk()
        for bad in (b"", b"PK\x05\x06", whole[:-30], whole + b"x", apk(("META-INF/CERT.RSA",))):
            with self.assertRaises(rs.SignError):
                rs.sections(bad)


if __name__ == "__main__":
    unittest.main()
