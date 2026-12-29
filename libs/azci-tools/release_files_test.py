#!/usr/bin/env python3
"""Unit tests for release_files.py: a file passes when a signed manifest names its size and its SHA-256."""
import hashlib
import subprocess
import unittest
from unittest import mock

import release_check
import release_files as mod
from release_files import Fault

FILE = b"the program " * 200_000  # 2.4 MB, so it is read in three parts
TARGET = "server-x86_64-unknown-linux-musl"


def digest(data):
    return "sha384:" + hashlib.sha384(data).hexdigest()


def manifest(program="azproxy", serial="2026122401", platform="server-x86_64-linux", data=FILE, size=None):
    line = f"file {platform} azproxy-{platform} {hashlib.sha256(data).hexdigest()} {len(data) if size is None else size}"
    return f"azlin-install-manifest 1\nprogram {program}\nversion 0.3.2\nserial {serial}\nissued 1\nnext x\n{line}\n".encode()


def mail_list(server=FILE, source=FILE):
    """The list of the mail server as stalwart/make-list.sh writes it: for one CPU the download of the project and our own build, then the source."""
    def named(data):
        return f"{hashlib.sha256(data).hexdigest()} {len(data)}"
    store = "https://tools.azlin.io/install/stalwart/stalwart-"
    return "\n".join([
        "azlin-mail-server 1", "program stalwart", "serial 2026122401", "issued 1", "version v1.4.0", "tool v2.0.1",
        f"file server x86_64-unknown-linux-musl {named(b'of the project')} https://github.com/stalwartlabs/stalwart/releases/download/v1.4.0/x.tar.gz",
        f"file server x86_64-unknown-linux-musl {named(server)} {store}server-x86_64-linux",
        f"file tool x86_64-unknown-linux-musl {named(b'the tool')} https://github.com/stalwartlabs/cli/releases/download/v2.0.1/x.tar.xz {store}tool-x86_64-linux",
        *([f"source {named(source)} {store}source"] if source else []), ""]).encode()


class ReleaseFiles(unittest.TestCase):
    def judge(self, text=None, signed=True, there=("manifest", "manifest.sig"), served=None, size=None, name="azproxy", altered=False, target=TARGET):
        text = manifest() if text is None else text
        row = {"name": name, "version": "2026122401", "target": target, "digest": digest(FILE), "size": len(FILE) if size is None else size}
        blobs, store = {row["digest"]: FILE if served is None else served}, {(name, row["version"], target): row}
        for part, data in (("manifest", text), ("manifest.sig", b"good" if signed else b"bad")):
            if part in there:
                store[(f"{name}-install", row["version"], part)] = {"digest": digest(data), "size": len(data)}
                blobs[digest(data)] = data + b"x" if altered else data

        def read(wanted, _):
            data = blobs[wanted]
            return (data[at:at + mod.PART] for at in range(0, len(data), mod.PART))

        def verify(got, signature):
            if (got, signature) != (text, b"good"):
                raise release_check.Refused("no")
        return mod.fault_of(row, store, read, verify)

    def test_a_file_that_a_signed_manifest_names_is_good(self):
        self.assertIsNone(self.judge())

    def test_a_row_without_a_manifest_or_without_its_signature_is_not(self):
        for there in ((), ("manifest",), ("manifest.sig",)):
            self.assertIs(self.judge(there=there), Fault.NO_MANIFEST)

    def test_the_name_of_a_program_of_ours_does_not_help(self):
        self.assertIs(self.judge(name="azci", there=()), Fault.NO_MANIFEST)
        self.assertIs(self.judge(name="azci"), Fault.OTHER_RELEASE)

    def test_a_manifest_that_the_key_did_not_sign_or_that_was_altered_is_not(self):
        self.assertIs(self.judge(signed=False), Fault.NOT_SIGNED)
        self.assertIs(self.judge(altered=True), Fault.ALTERED)

    def test_a_manifest_of_another_serial_or_platform_or_size_or_file_is_not(self):
        self.assertIs(self.judge(manifest(serial="2026122301")), Fault.OTHER_RELEASE)
        self.assertIs(self.judge(manifest(platform="server-aarch64-linux")), Fault.NOT_NAMED)
        self.assertIs(self.judge(manifest(size=5)), Fault.SIZE)
        self.assertIs(self.judge(manifest(data=FILE[::-1])), Fault.BYTES)

    def test_our_own_build_of_the_mail_server_and_its_source_are_named_by_the_list_of_the_mail_server(self):
        self.assertIsNone(self.judge(mail_list(), name="stalwart"))
        self.assertIsNone(self.judge(mail_list(), name="stalwart", target="source"))

    def test_a_file_that_the_list_of_the_mail_server_does_not_name_is_not(self):
        judge = lambda text, target=TARGET: self.judge(text, name="stalwart", target=target)
        self.assertIs(judge(mail_list(source=None), "source"), Fault.NOT_NAMED)
        self.assertIs(judge(mail_list(), "server-aarch64-unknown-linux-musl"), Fault.NOT_NAMED)
        self.assertIs(judge(mail_list(server=FILE[::-1])), Fault.BYTES)
        # the build of the project is in the list with the address of the project: it is no file for our store
        self.assertIs(self.judge(mail_list(server=b"ours"), name="stalwart"), Fault.SIZE)
        with self.assertRaisesRegex(mod.rows.Wrong, "cannot be read: source"):
            judge(mail_list() + b"source abc\n")

    def test_a_file_that_the_store_has_packed_too_is_unpacked(self):
        packed = subprocess.run(["zstd", "-q", "-c"], input=FILE, capture_output=True, check=True).stdout
        store = {1: {"digest": "sha384:a", "encoding": "identity", "stored_size": len(FILE)}, 2: {"digest": "sha384:a", "encoding": "zstd", "stored_size": len(packed)}}
        with mock.patch.object(mod, "from_store", side_effect=lambda digest, size: iter([packed[:size]])):
            self.assertEqual(b"".join(mod.reader(store)("sha384:a", len(FILE))), FILE)

    def test_a_packed_file_that_grows_beyond_its_size_is_stopped(self):
        size, taken = 3 * mod.PART, 0
        packed = subprocess.run(["zstd", "-q", "-c"], input=bytes(64 * mod.PART), capture_output=True, check=True).stdout
        for part in mod.unpacked([packed], size):
            taken += len(part)
        self.assertEqual(taken, size + mod.PART)

    def test_a_store_that_serves_other_bytes_is_not(self):
        self.assertIs(self.judge(served=FILE[:-1] + b"!"), Fault.BYTES)
        self.assertIs(self.judge(served=FILE[:-1]), Fault.BYTES)


if __name__ == "__main__":
    unittest.main()
