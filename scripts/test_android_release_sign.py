"""Tests of scripts/android/release_sign.py: the signing block of a small APK, and the way of the key. No keychain: the key is made for
the test, and a small program stands in for `security`."""
import contextlib
import hashlib
import io
import pathlib
import shutil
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

    def test_the_signature_is_the_one_android_expects(self):
        """Read with the numbers of the format as Google writes them down (source.android.com, APK Signature Scheme v2), none of them
        taken from the script."""
        plain = apk()
        out = self.sign(plain)
        with zipfile.ZipFile(io.BytesIO(out)) as z:
            self.assertIsNone(z.testzip())
        directory = struct.unpack_from("<I", out, len(out) - 22 + 16)[0]
        self.assertEqual(out[directory:directory + 4], b"PK\x01\x02")
        self.assertEqual(out[directory - 16:directory], b"APK Sig Block 42")
        size = struct.unpack_from("<Q", out, directory - 24)[0]
        start = directory - size - 8
        self.assertEqual(struct.unpack_from("<Q", out, start)[0], size)
        pair, ident = struct.unpack_from("<QI", out, start + 8)
        self.assertEqual((pair, ident), (size - 24 - 8, 0x7109871A))
        signer = take(take(out[start + 20:directory - 24])[0])[0]
        data, rest = take(signer)
        signatures, rest = take(rest)
        self.assertEqual(take(rest), (self.public, b""))
        digests, rest = take(data)
        certificates, attributes = take(rest)
        self.assertEqual(take(certificates), (b"certificate", b""))
        self.assertEqual(attributes, struct.pack("<I", 0))
        digest = take(digests)[0]
        self.assertEqual(struct.unpack_from("<I", digest)[0], 0x0104)
        # the digest: SHA-512 over 1 MiB pieces of the entries, the directory and the end record as it was before signing
        old = struct.unpack_from("<I", plain, len(plain) - 22 + 16)[0]
        pieces = b""
        count = 0
        for part in (plain[:old], plain[old:len(plain) - 22], plain[len(plain) - 22:]):
            while part:
                piece, part = part[:1048576], part[1048576:]
                pieces += hashlib.sha512(b"\xa5" + len(piece).to_bytes(4, "little") + piece).digest()
                count += 1
        self.assertGreater(count, 5, "the file has to be larger than one piece")
        self.assertEqual(take(digest[4:]), (hashlib.sha512(b"\x5a" + count.to_bytes(4, "little") + pieces).digest(), b""))
        signature = take(signatures)[0]
        self.assertEqual(struct.unpack_from("<I", signature)[0], 0x0104)
        with tempfile.TemporaryDirectory() as d:
            sig, pub = pathlib.Path(d, "sig"), pathlib.Path(d, "pub")
            sig.write_bytes(take(signature[4:])[0])
            pub.write_bytes(self.public)
            done = subprocess.run(["openssl", "dgst", "-sha512", "-verify", str(pub), "-keyform", "DER", "-signature", str(sig)], input=data, capture_output=True)
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_signing_again_replaces_the_signature(self):
        once = self.sign(apk())
        self.assertEqual(self.sign(once), once)

    def test_the_signers_of_an_apk(self):
        once = self.sign(apk())
        ours, other = hashlib.sha256(b"certificate").hexdigest(), hashlib.sha256(b"another").hexdigest()
        self.assertEqual(rs.signers(once), {ours})
        self.assertEqual(rs.signers(apk()), set())
        # the block as the schemes v3 and v3.1 write it, and one that is no signature (the padding of apksigner)
        at = rs.places(once)[0] + 16
        for scheme, found in ((0xF05368C0, {ours}), (0x1B93AD61, {ours}), (0x42726577, set())):
            self.assertEqual(rs.signers(once[:at] + struct.pack("<I", scheme) + once[at + 4:]), found, hex(scheme))
        # a second block behind the first one, of somebody else
        twice = rs.signed(apk(), b"another", self.public, lambda text: b"")
        (a, end, _), (b, stop, _) = rs.places(once), rs.places(twice)
        pairs = once[a + 8:end - 24] + twice[b + 8:stop - 24]
        size = struct.pack("<Q", len(pairs) + 24)
        block = size + pairs + size + rs.MAGIC
        entries, directory, tail = rs.sections(once)
        tail = tail[:16] + struct.pack("<I", len(entries) + len(block)) + tail[20:]
        self.assertEqual(rs.signers(entries + block + directory + tail), {ours, other})

    def test_a_damaged_signing_block_names_no_signer(self):
        once = self.sign(apk())
        at = rs.places(once)[0]
        for where in (8, 20, 24, 28, 32):
            with self.subTest(where), self.assertRaises(rs.SignError):
                rs.signers(once[:at + where] + b"\xff\xff\xff\x7f" + once[at + where + 4:])

    def test_what_is_no_plain_apk_is_refused(self):
        whole = apk()
        for bad in (b"", b"PK\x05\x06", whole[:-30], whole + b"x", apk(("META-INF/CERT.RSA",))):
            with self.assertRaises(rs.SignError):
                rs.sections(bad)


# What `security` does with the three commands the script gives it. Files in its folder make it fail: `deny` (the owner says no to the
# question), `full` (the item cannot be added), `unsure` (it is added, and an error comes all the same), `locked` (it cannot say what it has),
# `blind` (it says "not there" whatever it has). `calls` is what stood in its arguments.
STAND_IN = """#!{python} -I
import pathlib, shlex, sys
here = pathlib.Path(__file__).parent
item, args = here / "item", sys.argv[1:]
if args != ["-i"]:
    assert args[:5] == ["find-generic-password", "-a", "azlin-release", "-s", "azlin-android-signing-key"], args
with open(here / "calls", "a") as f:
    f.write(repr(args) + chr(10))
if args == ["-i"]:
    if (here / "full").exists():
        sys.exit(1)
    line = shlex.split(sys.stdin.readline())
    assert line[0] == "add-generic-password" and line[line.index("-T") + 1] == ""
    assert line[line.index("-a") + 1] == "azlin-release" and line[line.index("-s") + 1] == "azlin-android-signing-key"
    if item.exists():
        sys.exit(45)
    item.write_text(line[line.index("-w") + 1])
    sys.exit(1 if (here / "unsure").exists() else 0)
elif (here / "locked").exists():
    sys.exit(36)
elif not item.exists() or (here / "blind").exists():
    sys.exit(44)
elif "-w" in args:
    if (here / "deny").exists():
        sys.exit(128)
    print(item.read_text())
"""


class Key(unittest.TestCase):
    def test_the_programs_are_the_ones_of_macos_not_the_first_of_a_path(self):
        source = pathlib.Path(rs.__file__).read_text(encoding="utf-8")
        self.assertIn('\nOPENSSL = "/usr/bin/openssl"\n', source)
        self.assertIn('\nSECURITY = "/usr/bin/security" ', source)
        self.assertNotIn('["security"', source)
        self.assertNotIn('["openssl"', source)

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.d = pathlib.Path(folder.name)
        program = self.d / "security"
        program.write_text(STAND_IN.replace("{python}", sys.executable))
        program.chmod(0o700)
        self.cert = self.d / "cert.pem"
        for name, value in (("OPENSSL", "openssl"), ("SECURITY", str(program)), ("PIN", self.d / "release_cert.sha256")):
            self.addCleanup(setattr, rs, name, getattr(rs, name))
            setattr(rs, name, value)

    def run_it(self, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = rs.main([str(a) for a in args])
        self.assertEqual(code, 0)
        return out.getvalue()

    def test_a_key_is_made_once_and_signs(self):
        said = self.run_it("create", self.cert)
        secret = (self.d / "item").read_text().strip()
        source, target = self.d / "in.apk", self.d / "out.apk"
        source.write_bytes(apk())
        said += self.run_it("sign", self.cert, source, target)
        self.assertEqual(rs.sections(target.read_bytes())[:2], rs.sections(source.read_bytes())[:2])
        # Google's own check, where an SDK is there (the archive has no manifest it could read the API level from)
        checker = shutil.which("apksigner")
        if checker:
            done = subprocess.run([checker, "verify", "--verbose", "--min-sdk-version", "24", str(target)], capture_output=True, text=True)
            self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
            self.assertIn("(APK Signature Scheme v2): true", done.stdout)
        for text in (said, (self.d / "calls").read_text(), self.cert.read_text()):
            self.assertNotIn(secret[40:80], text)
        self.assertIn("never Always Allow", said)
        self.assertIn("scripts/android/release_cert.sha256", said)
        self.assertIn("backup", said)
        self.assertIn("already", self.run_it("create", self.cert))
        self.assertEqual((self.d / "item").read_text().strip(), secret)

    def test_a_refused_question_leaves_a_certificate_and_the_next_run_finishes(self):
        (self.d / "deny").touch()
        with self.assertRaises(rs.SignError):
            self.run_it("create", self.cert)
        self.assertTrue(self.cert.exists() and (self.d / "item").exists())
        (self.d / "deny").unlink()
        self.assertIn("already", self.run_it("create", self.cert))

    def test_a_key_that_was_not_taken_leaves_nothing(self):
        (self.d / "full").touch()
        with self.assertRaises(rs.SignError):
            self.run_it("create", self.cert)
        self.assertFalse(self.cert.exists() or (self.d / "item").exists())
        (self.d / "full").unlink()
        self.run_it("create", self.cert)

    def test_the_certificate_of_a_key_that_is_or_may_be_stored_is_never_deleted(self):
        for trouble in ("unsure", "blind"):
            (self.d / trouble).touch()
            with self.assertRaises(rs.SignError):
                self.run_it("create", self.cert)
            self.assertTrue(self.cert.exists() and (self.d / "item").exists(), trouble)
            (self.d / trouble).unlink()
            self.assertIn("already", self.run_it("create", self.cert))
            self.cert.unlink()
            (self.d / "item").unlink()

    def test_no_second_key_is_made_where_the_first_is_only_missing(self):
        self.run_it("create", self.cert)
        self.pin()
        (self.d / "item").unlink()
        for target in (self.cert, self.d / "other.pem"):
            with self.assertRaisesRegex(rs.SignError, "backup"):
                self.run_it("create", target)
        rs.PIN.unlink()
        with self.assertRaisesRegex(rs.SignError, "backup"):
            self.run_it("create", self.cert)
        self.assertFalse((self.d / "item").exists() or (self.d / "other.pem").exists())

    def test_the_certificate_of_another_key_is_refused(self):
        self.run_it("create", self.cert)
        other = self.d / "other.pem"
        subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "/dev/null", "-out", str(other), "-subj", "/CN=Azlin"],
                       capture_output=True, check=True)
        source = self.d / "in.apk"
        source.write_bytes(apk())
        for args in (("create", other), ("sign", other, source, self.d / "out.apk")):
            with self.assertRaisesRegex(rs.SignError, "not the certificate of the key"):
                self.run_it(*args)
        self.assertFalse((self.d / "out.apk").exists())

    def test_a_pin_stays_when_the_keychain_has_another_key(self):
        self.run_it("create", self.cert)
        self.pin()
        self.assertNotIn("commit", self.run_it("create", self.cert))
        rs.PIN.write_text("0" * 64)
        with self.assertRaisesRegex(rs.SignError, "Never change release_cert.sha256"):
            self.run_it("create", self.cert)
        self.assertEqual(rs.PIN.read_text(), "0" * 64)

    def test_the_pin_is_read_as_people_write_it_and_nothing_else_passes_for_one(self):
        self.run_it("create", self.cert)
        source = self.d / "in.apk"
        source.write_bytes(apk())
        said = self.run_it("cert", self.cert)
        digest = said.split()[1]
        for text in (said, digest.upper(), ":".join(digest[i:i + 2] for i in range(0, 64, 2))):
            rs.PIN.write_text(text, encoding="utf-8")
            self.run_it("sign", self.cert, source, self.d / "out.apk")
        for text in ("", "Prüfsumme", digest[:-1], digest + "0", digest + " " + digest):
            rs.PIN.write_text(text, encoding="latin-1")
            with self.assertRaisesRegex(rs.SignError, "does not hold one SHA-256"):
                self.run_it("sign", self.cert, source, self.d / "out.apk")

    def pin(self):
        rs.PIN.write_text(hashlib.sha256(rs.certificate(self.cert)[0]).hexdigest() + "\n", encoding="ascii")

    def test_a_keychain_that_cannot_answer_stops_everything(self):
        (self.d / "locked").touch()
        with self.assertRaises(rs.SignError):
            self.run_it("create", self.cert)
        self.assertFalse(self.cert.exists() or (self.d / "item").exists())

    def test_a_folder_that_is_not_there_stops_before_the_key_is_stored(self):
        with self.assertRaises(OSError):
            self.run_it("create", self.d / "nowhere" / "cert.pem")
        self.assertFalse((self.d / "item").exists())

    def test_a_lost_certificate_is_not_made_again(self):
        self.run_it("create", self.cert)
        self.pin()
        self.cert.unlink()
        # the way out by deleting the key is named only as long as no pin says that the key is in use
        for pinned in (True, False):
            with self.assertRaisesRegex(rs.SignError, "put the certificate back") as said:
                self.run_it("create", self.cert)
            self.assertEqual("delete" in str(said.exception), not pinned)
            self.assertTrue((self.d / "item").exists() and not self.cert.exists())
            rs.PIN.unlink(missing_ok=True)

    def test_another_certificate_of_the_same_key_is_refused_once_the_first_is_named(self):
        self.run_it("create", self.cert)
        self.pin()
        source, other = self.d / "in.apk", self.d / "other.pem"
        source.write_bytes(apk())
        other.write_bytes(rs.run(["openssl", "req", "-new", "-x509", "-days", "9", "-subj", "/CN=Azlin", "-key", "KEY"], secret=rs.load_key()))
        self.run_it("sign", self.cert, source, self.d / "out.apk")
        with self.assertRaisesRegex(rs.SignError, "refuse the update"):
            self.run_it("sign", other, source, self.d / "other.apk")
        self.assertFalse((self.d / "other.apk").exists())


if __name__ == "__main__":
    unittest.main()
